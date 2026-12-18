//! Orders a graph without recursion, and finds where it loops.
//!
//! Derives that read each other, facts, functions that call each other,
//! actions that run or bind each other and shapes that hold each other are
//! each a graph the checker must walk. A text can make any of them as long
//! as it likes, so none is walked by recursion: the walk keeps its own
//! stack, and its work is linear in the nodes and edges, each charged to
//! the meter.

use super::meter::Meter;
use crate::syntax::Span;

/// An edge: to a node, and where in the text the edge is written.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Edge {
    pub to: usize,
    pub at: Span,
}

/// What a walk of a graph found.
pub(crate) struct Walked {
    /// Every node, each after every node it reaches first, except along
    /// an edge that closes a loop.
    pub order: Vec<usize>,
    /// Each edge that closes a loop: from a node, to one already on the
    /// path that reaches it. Each loop has at least one.
    pub loops: Vec<(usize, Edge)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mark {
    New,
    OnPath,
    Done,
}

/// Walks `edges` (one list per node, to nodes below `edges.len()`) from
/// every node in order. An edge to a node out of range is ignored. Each
/// node and each edge charges `meter` once; once it is spent the walk
/// stops, and what it found is incomplete.
pub(crate) fn walk(edges: &[Vec<Edge>], meter: &Meter) -> Walked {
    let count = edges.len();
    let mut marks = vec![Mark::New; count]; // unmetered: one mark for each node, which the caller built
    let mut order = Vec::new();
    let mut loops = Vec::new();
    // Each frame: a node, and how many of its edges have been followed.
    let mut stack: Vec<(usize, usize)> = Vec::new();
    for start in meter.each(0..count) {
        if marks.get(start) != Some(&Mark::New) {
            continue;
        }
        if let Some(mark) = marks.get_mut(start) {
            *mark = Mark::OnPath;
        }
        stack.push((start, 0));
        while let Some(&(node, next)) = stack.last() {
            if !meter.charge(1) {
                break;
            }
            let edge = edges.get(node).and_then(|out| out.get(next)).copied();
            let Some(edge) = edge else {
                if let Some(mark) = marks.get_mut(node) {
                    *mark = Mark::Done;
                }
                order.push(node);
                stack.pop();
                continue;
            };
            if let Some(frame) = stack.last_mut() {
                frame.1 = next.saturating_add(1);
            }
            match marks.get(edge.to) {
                Some(Mark::New) => {
                    if let Some(mark) = marks.get_mut(edge.to) {
                        *mark = Mark::OnPath;
                    }
                    stack.push((edge.to, 0));
                }
                Some(Mark::OnPath) => loops.push((node, edge)),
                Some(Mark::Done) | None => {}
            }
        }
    }
    Walked { order, loops }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edge(to: usize) -> Edge {
        Edge { to, at: Span::default() }
    }

    fn walk_all(edges: &[Vec<Edge>]) -> Walked {
        walk(edges, &Meter::new(u64::MAX))
    }

    #[test]
    fn a_chain_is_ordered_from_its_end() {
        let walked = walk_all(&[vec![edge(1)], vec![edge(2)], vec![]]);
        assert_eq!(walked.order, [2, 1, 0]);
        assert!(walked.loops.is_empty());
    }

    #[test]
    fn a_loop_is_found_once() {
        let walked = walk_all(&[vec![edge(1)], vec![edge(0)], vec![edge(2)]]);
        let found: Vec<(usize, usize)> = walked.loops.iter().map(|(from, edge)| (*from, edge.to)).collect();
        assert_eq!(found, [(1, 0), (2, 2)]);
        assert_eq!(walked.order.len(), 3);
    }

    #[test]
    fn a_very_long_chain_needs_no_stack() {
        let count: usize = 1_000_000;
        let edges: Vec<Vec<Edge>> = (0..count)
            .map(|node| {
                let next = node.saturating_add(1);
                if next < count { vec![edge(next)] } else { vec![] }
            })
            .collect();
        let walked = std::thread::Builder::new()
            .stack_size(64 << 10)
            .spawn(move || walk_all(&edges).order.len())
            .map(|thread| thread.join().ok());
        assert_eq!(walked.ok().flatten(), Some(count));
    }
}
