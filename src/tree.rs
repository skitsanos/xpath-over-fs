use crate::{TreeError, native};
use std::cell::{Cell, OnceCell, RefCell};
use std::cmp::Ordering;
use std::fmt;
use std::ops::Range;
use std::path::{Path, PathBuf};

mod attributes;
#[cfg(test)]
mod evaluation_tests;
pub use attributes::{ATTRIBUTE_NAMES, Attribute};

/// Node kinds in the native tree. Only the document and directories have children.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NodeKind {
    Document,
    Directory,
    File,
    Symlink,
    Other,
}

impl NodeKind {
    pub(crate) fn local_name(self) -> Option<&'static str> {
        match self {
            Self::Document => None,
            Self::Directory => Some("directory"),
            Self::File => Some("file"),
            Self::Symlink => Some("symlink"),
            Self::Other => Some("other"),
        }
    }
}

const DOCUMENT: usize = 0;
const ROOT: usize = 1;

type Listing = Result<Range<usize>, TreeError>;

struct Entry {
    path: Option<PathBuf>,
    kind: NodeKind,
    parent: Option<usize>,
    depth: Option<usize>,
    children: Option<Listing>,
    // Keep the full native metadata off the hot path for name-only traversals.
    metadata: OnceCell<Box<Result<std::fs::Metadata, TreeError>>>,
}

impl Entry {
    fn document() -> Self {
        Self {
            path: None,
            kind: NodeKind::Document,
            parent: None,
            depth: None,
            children: Some(Ok(ROOT..ROOT + 1)),
            metadata: OnceCell::new(),
        }
    }

    fn native(path: PathBuf, kind: NodeKind, parent: usize, depth: usize) -> Self {
        Self {
            path: Some(path),
            kind,
            parent: Some(parent),
            depth: Some(depth),
            children: (kind != NodeKind::Directory).then_some(Ok(0..0)),
            metadata: OnceCell::new(),
        }
    }
}

/// One query's lazy view of a directory. Entries are appended in sibling groups.
/// Their indices are stable identities, independent of discovery order.
pub struct NativeTree {
    entries: RefCell<Vec<Entry>>,
    access: native::Access,
    metadata_reads: Cell<usize>,
    directory_reads: Cell<usize>,
}

impl NativeTree {
    /// Validate the supplied directory without enumerating its contents.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, TreeError> {
        Self::open_with(path.as_ref(), native::Access::default())
    }

    pub(crate) fn open_with(path: &Path, access: native::Access) -> Result<Self, TreeError> {
        Ok(Self::from_root(native::root_path(path)?, access))
    }

    pub(crate) fn from_root(path: PathBuf, access: native::Access) -> Self {
        let root = Entry::native(path, NodeKind::Directory, DOCUMENT, 0);
        Self {
            entries: RefCell::new(vec![Entry::document(), root]),
            access,
            metadata_reads: Cell::new(0),
            directory_reads: Cell::new(0),
        }
    }

    /// The synthetic document, which has no filesystem path or parent.
    pub fn document(&self) -> Node<'_> {
        self.node(DOCUMENT)
    }

    /// The supplied directory at depth zero.
    pub fn root(&self) -> Node<'_> {
        self.node(ROOT)
    }

    /// Attribute metadata read attempts, including failures, for this tree.
    /// Excludes root validation, directory checks, entry classification and cache hits.
    pub fn metadata_reads(&self) -> usize {
        self.metadata_reads.get()
    }

    /// Directory listing attempts, excluding cache hits.
    pub fn directory_reads(&self) -> usize {
        self.directory_reads.get()
    }

    /// Entries discovered so far, including the root and excluding the document.
    pub fn entry_count(&self) -> usize {
        self.entries.borrow().len() - 1
    }

    pub(crate) fn into_skipped(self) -> Vec<TreeError> {
        self.access.into_skipped()
    }

    fn node(&self, index: usize) -> Node<'_> {
        Node { tree: self, index }
    }

    fn child_range(&self, index: usize) -> Listing {
        self.bounded_range(index, usize::MAX)
            .expect("an unlimited listing cannot exceed its allowance")
    }

    fn bounded_range(&self, index: usize, allowance: usize) -> Option<Listing> {
        let mut entries = self.entries.borrow_mut();
        let parent = &entries[index];
        if let Some(listing) = &parent.children {
            return Some(listing.clone());
        }

        // Only a native directory can have an uninitialized listing.
        let path = parent.path.as_deref().expect("directory has a path");
        let depth = parent.depth.expect("directory has a depth") + 1;
        self.directory_reads.set(self.directory_reads.get() + 1);
        let is_root = index == ROOT;
        let listing = native::children(path, is_root, allowance, &self.access)
            .or_else(|error| {
                self.access.absorb_listing(error, is_root)?;
                Ok(Some(Vec::new()))
            })
            .transpose()?
            .map(|children| {
                let start = entries.len();
                entries.extend(
                    children
                        .into_iter()
                        .map(|(path, kind)| Entry::native(path, kind, index, depth)),
                );
                start..entries.len()
            });
        entries[index].children = Some(listing.clone());
        Some(listing)
    }
}

/// A copyable handle that belongs to a single tree. Reopening the same path
/// creates distinct identities. Nodes from different trees are unordered.
#[derive(Clone, Copy)]
pub struct Node<'tree> {
    tree: &'tree NativeTree,
    index: usize,
}

impl<'tree> Node<'tree> {
    pub(crate) fn index(self) -> usize {
        self.index
    }

    pub fn kind(self) -> NodeKind {
        self.tree.entries.borrow()[self.index].kind
    }

    /// Absolute native path, or `None` for the synthetic document.
    pub fn path(self) -> Option<PathBuf> {
        self.tree.entries.borrow()[self.index].path.clone()
    }

    /// Zero for the supplied directory, and absent for the document.
    pub fn depth(self) -> Option<usize> {
        self.tree.entries.borrow()[self.index].depth
    }

    pub fn parent(self) -> Option<Self> {
        self.tree.entries.borrow()[self.index]
            .parent
            .map(|i| self.tree.node(i))
    }

    /// Immediate children in native filename order. Both successful listings
    /// and failures are cached for the lifetime of the tree.
    pub fn children(
        self,
    ) -> Result<impl DoubleEndedIterator<Item = Self> + ExactSizeIterator + 'tree, TreeError> {
        Ok(self
            .tree
            .child_range(self.index)?
            .map(move |i| self.tree.node(i)))
    }

    /// Contiguous listing indices let sibling scans start next to the file.
    pub(crate) fn siblings_on_axis(
        self,
        preceding: bool,
    ) -> Result<impl Iterator<Item = Self> + 'tree, TreeError> {
        let parent = self.parent().expect("file has a parent");
        let range = self.tree.child_range(parent.index)?;
        let mut indices = if preceding {
            range.start..self.index
        } else {
            self.index + 1..range.end
        };
        Ok(std::iter::from_fn(move || {
            let i = if preceding {
                indices.next_back()
            } else {
                indices.next()
            };
            i.map(|i| self.tree.node(i))
        }))
    }

    /// Cached children cost no additional entries. None signals budget exhaustion.
    pub(crate) fn bounded_children(
        self,
        allowance: usize,
    ) -> Option<Result<impl DoubleEndedIterator<Item = Self> + 'tree, TreeError>> {
        let listing = self.tree.bounded_range(self.index, allowance)?;
        Some(listing.map(|indices| indices.map(move |i| self.tree.node(i))))
    }

    /// Visit this node, then its descendants in document order. Requesting the
    /// next item expands the last node. A read failure terminates the walk.
    pub fn preorder(self) -> impl Iterator<Item = Result<Self, TreeError>> + 'tree {
        let mut pending = Vec::new();
        let mut expand = Some(self.index);
        let descendants = std::iter::from_fn(move || {
            if let Some(index) = expand.take() {
                match self.tree.child_range(index) {
                    Ok(range) => pending.push(range),
                    Err(error) => {
                        pending.clear();
                        return Some(Err(error));
                    }
                }
            }
            while let Some(siblings) = pending.last_mut() {
                if let Some(index) = siblings.next() {
                    let node = self.tree.node(index);
                    if node.kind() == NodeKind::Directory {
                        expand = Some(index);
                    }
                    return Some(Ok(node));
                }
                pending.pop();
            }
            None
        });
        std::iter::once(Ok(self)).chain(descendants)
    }
}

impl fmt::Debug for Node<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Node")
            .field("kind", &self.kind())
            .field("path", &self.path())
            .finish()
    }
}

impl PartialEq for Node<'_> {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self.tree, other.tree) && self.index == other.index
    }
}

impl Eq for Node<'_> {}

impl PartialOrd for Node<'_> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        if !std::ptr::eq(self.tree, other.tree) {
            return None;
        }
        let entries = self.tree.entries.borrow();
        let (a, b) = (&entries[self.index], &entries[other.index]);
        // Siblings are stored together in name order, and most comparisons
        // are between siblings, so avoid parsing their paths.
        if a.parent == b.parent {
            return Some(self.index.cmp(&other.index));
        }
        // Path comparison uses components, so a parent precedes its entire
        // subtree and names decide order even after out-of-order reads.
        Some(a.path.cmp(&b.path))
    }
}
