//! Per-document memo for evaluations that only depend on the document
//! (barrierlab#69): the nodes on the `descendant` axis of the root that
//! pass a node test, and, over such a list, which nodes carry an attribute
//! with a given value.
//!
//! Both are pure functions of the document, so caching them never changes
//! a result. A cache binds itself to the first root it sees; evaluating
//! against another document simply bypasses it.

use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use super::axes;
use xpath_eval::{Node, NodeKind};

/// A node test with its prefix resolved, in a form usable as a map key.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum TestKey {
    Node,
    Kind(NodeKind),
    ProcessingInstruction(String),
    NamespaceWildcard(NodeKind, String),
    Name(NodeKind, Option<String>, String),
}

/// Over one cached node list: the positions (ascending) of the nodes with
/// an attribute of one name, overall and by the attribute's value.
#[derive(Default)]
pub(crate) struct AttributeIndex {
    pub(crate) present: Vec<u32>,
    pub(crate) by_value: HashMap<String, Vec<u32>>,
}

/// Memo for one document, shared by every evaluation against it. Hand it
/// to [`super::EvaluationContext::cache`]; drop it when the document goes
/// away.
pub struct DocumentCache<N> {
    root: OnceCell<N>,
    all: OnceCell<Rc<[N]>>,
    lists: RefCell<HashMap<TestKey, Rc<[N]>>>,
    indexes: RefCell<HashMap<(TestKey, TestKey), Rc<AttributeIndex>>>,
}

impl<N> Default for DocumentCache<N> {
    fn default() -> Self {
        DocumentCache {
            root: OnceCell::new(),
            all: OnceCell::new(),
            lists: RefCell::new(HashMap::new()),
            indexes: RefCell::new(HashMap::new()),
        }
    }
}

impl<N> DocumentCache<N> {
    pub fn new() -> Self {
        Self::default()
    }
}

impl<'a, N: Node<'a>> DocumentCache<N> {
    /// Whether this cache belongs to the document whose root is `root`.
    /// Only a root node identifies a document; anything else is not served.
    fn serves(&self, root: N) -> bool {
        root.kind() == NodeKind::Root && *self.root.get_or_init(|| root) == root
    }

    /// The descendants of `root` that pass `matches`, in document order.
    pub(crate) fn descendants(
        &self,
        root: N,
        key: &TestKey,
        matches: impl Fn(N) -> bool,
    ) -> Option<Rc<[N]>> {
        if !self.serves(root) {
            return None;
        }
        if let Some(list) = self.lists.borrow().get(key) {
            return Some(Rc::clone(list));
        }
        let all = self.all.get_or_init(|| axes::descendant(root).collect());
        let list: Rc<[N]> = if *key == TestKey::Node {
            Rc::clone(all)
        } else {
            all.iter().copied().filter(|&n| matches(n)).collect()
        };
        self.lists
            .borrow_mut()
            .insert(key.clone(), Rc::clone(&list));
        Some(list)
    }

    /// For the list cached under `list_key`, the positions of the nodes
    /// grouped by the value of their attributes that pass `attribute`.
    pub(crate) fn attribute_index(
        &self,
        list_key: &TestKey,
        list: &[N],
        attribute_key: &TestKey,
        attribute: impl Fn(N) -> bool,
    ) -> Rc<AttributeIndex> {
        let key = (list_key.clone(), attribute_key.clone());
        if let Some(index) = self.indexes.borrow().get(&key) {
            return Rc::clone(index);
        }
        let mut index = AttributeIndex::default();
        for (position, &n) in list.iter().enumerate() {
            let position = u32::try_from(position).expect("node list exceeds u32::MAX");
            for a in axes::attribute(n).filter(|&a| attribute(a)) {
                if index.present.last() != Some(&position) {
                    index.present.push(position);
                }
                a.with_string_value(|value| {
                    if let Some(positions) = index.by_value.get_mut(value) {
                        if positions.last() != Some(&position) {
                            positions.push(position);
                        }
                    } else {
                        index.by_value.insert(value.to_owned(), vec![position]);
                    }
                });
            }
        }
        let index = Rc::new(index);
        self.indexes.borrow_mut().insert(key, Rc::clone(&index));
        index
    }
}
