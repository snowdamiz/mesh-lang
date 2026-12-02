//! Exact arithmetic expression trees from the isolated production source fixture.
use mesh_verify_core::scalar::{BinaryOp as B, Model, Node, NodeId, Sort};

struct Builder(Vec<Node>);

impl Builder {
    fn push(&mut self, node: Node) -> NodeId {
        let id = self.0.len() as NodeId;
        self.0.push(node);
        id
    }
    fn int(&mut self, n: i64) -> NodeId {
        self.push(Node::Int(n))
    }
    fn bin(&mut self, op: B, lhs: NodeId, rhs: NodeId) -> NodeId {
        self.push(Node::Binary { op, lhs, rhs })
    }
    fn select(&mut self, condition: NodeId, yes: NodeId, no: NodeId) -> NodeId {
        self.push(Node::Select { condition, yes, no })
    }
    fn body(&mut self, implementation: bool, false_boundary: bool) -> NodeId {
        let zero = self.int(0);
        let limit_negative = self.bin(B::Lt, 0, zero);
        let zero = self.int(0);
        let used_negative = self.bin(B::Lt, 1, zero);
        let bad = self.bin(B::Or, limit_negative, used_negative);
        let zero = self.int(0);
        let bytes_negative = self.bin(B::Lt, 2, zero);
        let bad = self.bin(B::Or, bad, bytes_negative);
        let (first, second) = if implementation { (2, 1) } else { (1, 2) };
        let oversized = self.bin(B::Gt, first, 0);
        let reject = self.bin(B::Or, bad, oversized);
        let outer_failure = self.int(-1);
        let remaining = self.bin(B::Sub, 0, first);
        let over = self.bin(
            if implementation && false_boundary {
                B::GtEq
            } else {
                B::Gt
            },
            second,
            remaining,
        );
        let inner_failure = self.int(-1);
        let sum = self.bin(B::Add, 1, 2);
        let inner = self.select(over, inner_failure, sum);
        self.select(reject, outer_failure, inner)
    }
}

pub fn reserve_budget(false_boundary: bool) -> Model {
    let mut b = Builder((0..3).map(|index| Node::Input { index }).collect());
    let actual = b.body(true, false_boundary);
    let expected = b.body(false, false);
    Model {
        inputs: vec![Sort::Int; 3],
        nodes: b.0,
        actual,
        expected,
    }
}
