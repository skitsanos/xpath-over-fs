//! Private XPath 1.0 evaluation core. See README.md and LICENSE.
//! Keep upstream module boundaries intact for straightforward comparisons.
#![allow(dead_code)]

mod cache;
mod eval;
mod functions;
mod value;

mod axes {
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
}

pub use eval::{EvaluationContext, evaluate};
pub use value::Value;
