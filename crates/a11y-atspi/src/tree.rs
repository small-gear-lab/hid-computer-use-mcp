//! Collects the nodes in tree order, parents before children, and stops at the limit.

use computer_use_core::{UiNode, UiTree};

/// The deepest level read below the window; it bounds the walk of a tree that is deeper than a person's UI.
pub const MAX_DEPTH: u32 = 40;

/// The longest the whole walk may take; what was read until then is returned, marked truncated.
pub const WALK_BUDGET_SECS: u64 = 20;

pub struct Builder {
    nodes: Vec<UiNode>,
    max_nodes: usize,
    truncated: bool,
}

impl Builder {
    pub fn new(max_nodes: usize) -> Self {
        Self {
            nodes: Vec::new(),
            max_nodes,
            truncated: false,
        }
    }

    pub fn is_full(&self) -> bool {
        self.nodes.len() >= self.max_nodes
    }

    pub fn mark_truncated(&mut self) {
        self.truncated = true;
    }

    /// Adds a node and returns its index, or `None` (marking the tree truncated) when full.
    pub fn push(&mut self, mut node: UiNode) -> Option<u32> {
        if self.is_full() {
            self.truncated = true;
            return None;
        }
        let index = self.nodes.len() as u32;
        node.index = index;
        self.nodes.push(node);
        Some(index)
    }

    pub fn finish(self) -> UiTree {
        UiTree {
            nodes: self.nodes,
            truncated: self.truncated,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(parent: Option<u32>) -> UiNode {
        UiNode {
            index: 999,
            parent,
            depth: u32::from(parent.is_some()),
            role: "label".into(),
            name: None,
            description: None,
            value: None,
            states: vec![],
            actions: vec![],
            bounds: None,
        }
    }

    #[test]
    fn nodes_are_numbered_in_order_and_the_tree_is_truncated_when_full() {
        let mut b = Builder::new(2);
        assert_eq!(b.push(node(None)), Some(0));
        assert_eq!(b.push(node(Some(0))), Some(1));
        assert!(b.is_full());
        assert_eq!(b.push(node(Some(0))), None);
        let tree = b.finish();
        assert!(tree.truncated);
        tree.validate().unwrap();
        assert_eq!(tree.nodes.len(), 2);
    }

    #[test]
    fn a_tree_that_fits_is_not_truncated() {
        let mut b = Builder::new(3);
        b.push(node(None));
        assert!(!b.finish().truncated);
    }
}
