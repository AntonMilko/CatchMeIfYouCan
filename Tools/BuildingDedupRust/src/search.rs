//! Global nearest neighbours in descriptor space. No physical dimensions.
use crate::geometry::D;
use rayon::prelude::*;
use std::{
    cmp::Ordering,
    collections::{BinaryHeap, HashSet},
};

pub fn normalize(raw: &[[f64; D]], use_counts: bool) -> Vec<[f64; D]> {
    if raw.is_empty() {
        return vec![];
    }
    let mut center = [0.; D];
    let mut scale = [1.; D];
    for j in 0..D {
        let mut v: Vec<_> = raw.iter().map(|r| r[j]).collect();
        v.sort_by(f64::total_cmp);
        center[j] = v[v.len() / 2];
        scale[j] = (v[v.len() * 3 / 4] - v[v.len() / 4]).max(0.05);
    }
    raw.iter()
        .map(|r| {
            std::array::from_fn(|j| {
                let weight = if j == 6 || j == 7 {
                    if use_counts { 0.35 } else { 0. }
                } else {
                    1.
                };
                (r[j] - center[j]) / scale[j] * weight
            })
        })
        .collect()
}
#[derive(Clone, Copy, Debug)]
struct Hit {
    distance: f64,
    id: usize,
}
impl PartialEq for Hit {
    fn eq(&self, b: &Self) -> bool {
        self.distance == b.distance && self.id == b.id
    }
}
impl Eq for Hit {}
impl PartialOrd for Hit {
    fn partial_cmp(&self, b: &Self) -> Option<Ordering> {
        Some(self.cmp(b))
    }
}
impl Ord for Hit {
    fn cmp(&self, b: &Self) -> Ordering {
        self.distance
            .total_cmp(&b.distance)
            .then(self.id.cmp(&b.id))
    }
}
struct Node {
    id: usize,
    axis: usize,
    left: Option<usize>,
    right: Option<usize>,
}
pub struct Tree {
    points: Vec<[f64; D]>,
    nodes: Vec<Node>,
    root: Option<usize>,
}
fn distance(a: &[f64; D], b: &[f64; D]) -> f64 {
    a.iter().zip(b).map(|(x, y)| (x - y) * (x - y)).sum()
}
impl Tree {
    pub fn new(points: Vec<[f64; D]>) -> Self {
        let mut ids: Vec<_> = (0..points.len()).collect();
        let mut tree = Self {
            points,
            nodes: vec![],
            root: None,
        };
        tree.root = tree.build(&mut ids);
        tree
    }
    fn build(&mut self, ids: &mut [usize]) -> Option<usize> {
        if ids.is_empty() {
            return None;
        }
        let axis = (0..D)
            .max_by(|&a, &b| {
                let spread = |j| {
                    let (lo, hi) = ids
                        .iter()
                        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), &i| {
                            (lo.min(self.points[i][j]), hi.max(self.points[i][j]))
                        });
                    hi - lo
                };
                spread(a).total_cmp(&spread(b))
            })
            .unwrap();
        let mid = ids.len() / 2;
        ids.select_nth_unstable_by(mid, |&a, &b| {
            self.points[a][axis]
                .total_cmp(&self.points[b][axis])
                .then(a.cmp(&b))
        });
        let id = ids[mid];
        let (left, right) = ids.split_at_mut(mid);
        let left = self.build(left);
        let right = self.build(&mut right[1..]);
        let index = self.nodes.len();
        self.nodes.push(Node {
            id,
            axis,
            left,
            right,
        });
        Some(index)
    }
    pub fn nearest(&self, id: usize, k: usize) -> Vec<usize> {
        if k == 0 {
            return vec![];
        }
        let mut heap = BinaryHeap::new();
        self.visit(self.root, id, k, &mut heap);
        let mut hits = heap.into_vec();
        hits.sort();
        hits.into_iter().map(|h| h.id).collect()
    }
    fn visit(&self, node: Option<usize>, id: usize, k: usize, heap: &mut BinaryHeap<Hit>) {
        let Some(index) = node else { return };
        let n = &self.nodes[index];
        let p = &self.points[id];
        let q = &self.points[n.id];
        if n.id != id {
            let hit = Hit {
                distance: distance(p, q),
                id: n.id,
            };
            if heap.len() < k {
                heap.push(hit)
            } else if heap.peek().is_some_and(|top| hit < *top) {
                heap.pop();
                heap.push(hit);
            }
        }
        let delta = p[n.axis] - q[n.axis];
        let (first, second) = if delta < 0. {
            (n.left, n.right)
        } else {
            (n.right, n.left)
        };
        self.visit(first, id, k, heap);
        if heap.len() < k || delta * delta <= heap.peek().map_or(f64::INFINITY, |h| h.distance) {
            self.visit(second, id, k, heap)
        }
    }
}
pub fn candidates(features: &[[f64; D]], k: usize) -> Vec<[u32; 2]> {
    let full = Tree::new(normalize(features, true));
    let no_counts = Tree::new(normalize(features, false));
    let rows: Vec<Vec<[u32; 2]>> = (0..features.len())
        .into_par_iter()
        .map(|id| {
            let (a, b) = (full.nearest(id, k), no_counts.nearest(id, k));
            let mut chosen = HashSet::new();
            let mut output = Vec::new();
            for rank in 0..k {
                for neighbour in [b.get(rank), a.get(rank)].into_iter().flatten() {
                    if chosen.len() < k && chosen.insert(*neighbour) {
                        output.push([id.min(*neighbour) as u32, id.max(*neighbour) as u32]);
                    }
                }
            }
            output
        })
        .collect();
    let mut pairs: Vec<_> = rows.into_iter().flatten().collect();
    pairs.sort_unstable();
    pairs.dedup();
    pairs
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tree_matches_brute_force() {
        let points: Vec<[f64; D]> = (0..111)
            .map(|i| std::array::from_fn(|j| ((i * 31 + j * 17) % 137) as f64))
            .collect();
        let tree = Tree::new(points.clone());
        for id in [0, 13, 57, 110] {
            let mut expected: Vec<_> = (0..points.len()).filter(|&i| i != id).collect();
            expected.sort_by(|&a, &b| {
                distance(&points[id], &points[a])
                    .total_cmp(&distance(&points[id], &points[b]))
                    .then(a.cmp(&b))
            });
            expected.truncate(12);
            assert_eq!(tree.nearest(id, 12), expected);
        }
    }
    #[test]
    fn no_counts_channel_ignores_tessellation_counts() {
        let a = [0.; D];
        let mut b = a;
        b[6] = 100.;
        b[7] = 100.;
        let normalized = normalize(&[a, b], false);
        assert_eq!(normalized[0], normalized[1]);
    }
    #[test]
    fn bounded_global_pairs() {
        let f: Vec<[f64; D]> = (0..100)
            .map(|i| std::array::from_fn(|j| (i + j) as f64))
            .collect();
        let pairs = candidates(&f, 10);
        assert!(pairs.len() <= 1000);
        assert!(pairs.iter().all(|p| p[0] < p[1]));
        assert!(pairs.windows(2).all(|p| p[0] < p[1]));
    }
    #[test]
    fn single_shape_has_no_pairs() {
        assert!(candidates(&[[0.; D]], 20).is_empty());
    }
}
