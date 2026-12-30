//! Private XPath 1.0 evaluation core. See README.md and LICENSE.
//! Keep upstream module boundaries intact for straightforward comparisons.
#![allow(dead_code)]

mod cache;
mod eval;
mod functions;
mod value;

mod axes {
    use std::ops::ControlFlow;
    pub use xpath_eval::{
        ancestor, ancestor_or_self, attribute, child, descendant, descendant_or_self, following,
        following_sibling, namespace, parent, preceding, preceding_sibling, self_axis,
    };

    pub fn root_of<'a, N: xpath_eval::Node<'a>>(mut node: N) -> N {
        while let Some(parent) = node.parent() {
            node = parent;
        }
        node
    }

    // Existence checks may stop at a directory without opening its listing.
    // Keep an iterator per ancestor to resume native preorder after a miss.
    pub fn visit_descendants<'a, N: xpath_eval::Node<'a>, B>(
        node: N,
        include_self: bool,
        mut visit: impl FnMut(N) -> ControlFlow<B>,
    ) -> ControlFlow<B> {
        if include_self {
            visit(node)?;
        }
        let mut stack = vec![node.children()];
        while let Some(children) = stack.last_mut() {
            if let Some(child) = children.next() {
                visit(child)?;
                stack.push(child.children());
            } else {
                stack.pop();
            }
        }
        ControlFlow::Continue(())
    }
}

pub use eval::{EvaluationContext, evaluate};
pub use value::Value;
