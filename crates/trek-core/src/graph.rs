//! A compact directed graph and the two algorithms nix-trek needs from it:
//! reachability and dominators.
//!
//! Store paths are dense `u32` ids. Edges live in flat arrays (compressed
//! sparse rows), not in a graph of heap objects, so a 100k-path store costs a
//! few megabytes.

/// Marks "no node" in `u32` arrays.
pub const NONE: u32 = u32::MAX;

/// A directed graph in compressed sparse row form.
#[derive(Debug, Clone, Default)]
pub struct Csr {
    offsets: Vec<u32>,
    targets: Vec<u32>,
}

impl Csr {
    /// Builds a graph with `n` nodes from an edge list. Self-edges are dropped
    /// (a store path referring to itself tells us nothing) and duplicates are
    /// removed.
    pub fn from_edges(n: usize, edges: &[(u32, u32)]) -> Self {
        let mut counts = vec![0u32; n + 1];
        for &(from, to) in edges {
            if from != to {
                counts[from as usize + 1] += 1;
            }
        }
        for i in 1..=n {
            counts[i] += counts[i - 1];
        }
        let offsets = counts.clone();
        let mut fill = counts;
        let mut targets = vec![0u32; offsets[n] as usize];
        for &(from, to) in edges {
            if from != to {
                let slot = &mut fill[from as usize];
                targets[*slot as usize] = to;
                *slot += 1;
            }
        }
        let mut csr = Csr { offsets, targets };
        csr.dedup();
        csr
    }

    /// Sorts each row and removes duplicates, in place.
    fn dedup(&mut self) {
        let n = self.len();
        let mut write = 0usize;
        let mut start = self.offsets[0] as usize;
        for v in 0..n {
            let end = self.offsets[v + 1] as usize;
            self.targets[start..end].sort_unstable();
            let row_start = write;
            for read in start..end {
                let x = self.targets[read];
                if write == row_start || self.targets[write - 1] != x {
                    self.targets[write] = x;
                    write += 1;
                }
            }
            start = end;
            self.offsets[v + 1] = write as u32;
        }
        self.targets.truncate(write);
        self.targets.shrink_to_fit();
    }

    /// Builds a graph from per-node successor lists given by a callback,
    /// without an intermediate edge list. Self-edges and duplicates are
    /// dropped.
    pub fn from_fn(n: usize, mut succ: impl FnMut(u32, &mut dyn FnMut(u32))) -> Self {
        let mut offsets = Vec::with_capacity(n + 1);
        offsets.push(0u32);
        let mut targets = Vec::new();
        for v in 0..n as u32 {
            succ(v, &mut |w| {
                if w != v {
                    targets.push(w);
                }
            });
            offsets.push(targets.len() as u32);
        }
        let mut csr = Csr { offsets, targets };
        csr.dedup();
        csr
    }

    /// Number of nodes.
    pub fn len(&self) -> usize {
        self.offsets.len().saturating_sub(1)
    }

    /// True when the graph has no nodes.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Number of edges.
    pub fn edge_count(&self) -> usize {
        self.targets.len()
    }

    /// The nodes `v` points to.
    pub fn succ(&self, v: u32) -> &[u32] {
        let v = v as usize;
        &self.targets[self.offsets[v] as usize..self.offsets[v + 1] as usize]
    }

    /// The same graph with every edge reversed, built by counting (no
    /// intermediate edge list).
    pub fn reversed(&self) -> Csr {
        let n = self.len();
        let mut offsets = vec![0u32; n + 1];
        for &w in &self.targets {
            offsets[w as usize + 1] += 1;
        }
        for i in 1..=n {
            offsets[i] += offsets[i - 1];
        }
        let mut fill = offsets.clone();
        let mut targets = vec![0u32; self.targets.len()];
        for v in 0..n as u32 {
            for &w in self.succ(v) {
                let slot = &mut fill[w as usize];
                targets[*slot as usize] = v;
                *slot += 1;
            }
        }
        // Sources were visited in increasing order, so each row is sorted
        // and (the input being deduplicated) free of duplicates.
        Csr { offsets, targets }
    }
}

/// Reusable visited-marks for repeated traversals: bumping a stamp is
/// cheaper than clearing a vector between runs.
pub struct Marks {
    stamp: u32,
    seen: Vec<u32>,
    stack: Vec<u32>,
}

impl Marks {
    pub fn new(n: usize) -> Self {
        Marks {
            stamp: 0,
            seen: vec![0; n],
            stack: Vec::new(),
        }
    }

    /// Visits every node reachable from `starts` (including the starts) and
    /// calls `f` once for each.
    pub fn reach(&mut self, g: &Csr, starts: &[u32], mut f: impl FnMut(u32)) {
        self.stamp = self.stamp.wrapping_add(1);
        if self.stamp == 0 {
            self.seen.fill(0);
            self.stamp = 1;
        }
        let stamp = self.stamp;
        self.stack.clear();
        for &s in starts {
            if self.seen[s as usize] != stamp {
                self.seen[s as usize] = stamp;
                self.stack.push(s);
            }
        }
        while let Some(v) = self.stack.pop() {
            f(v);
            for &w in g.succ(v) {
                if self.seen[w as usize] != stamp {
                    self.seen[w as usize] = stamp;
                    self.stack.push(w);
                }
            }
        }
    }
}

/// What each of many starts reaches, 64 starts at a time: one walk of the
/// graph per 64 rather than one per start. For each batch, calls
/// `f(first, v, bits)` once for every node `v` that some start of the
/// batch reaches, bit `i` of `bits` set when `starts[first + i]` does.
///
/// Within a batch, bits flow along the edges in reverse postorder, which
/// in a graph without cycles (a store's references) is one pass; a cycle
/// takes another pass, until nothing changes.
pub fn reach_many(g: &Csr, starts: &[u32], mut f: impl FnMut(usize, u32, u64)) {
    let n = g.len();
    // Reverse postorder of everything the starts reach, and each node's
    // place in it.
    let mut pos = vec![NONE; n];
    let mut post: Vec<u32> = Vec::new();
    let mut stack: Vec<(u32, usize)> = Vec::new();
    for &s in starts {
        if pos[s as usize] != NONE {
            continue;
        }
        pos[s as usize] = 0; // open
        stack.push((s, 0));
        while let Some(&mut (v, ref mut i)) = stack.last_mut() {
            let succ = g.succ(v);
            if let Some(&w) = succ.get(*i) {
                *i += 1;
                if pos[w as usize] == NONE {
                    pos[w as usize] = 0;
                    stack.push((w, 0));
                }
            } else {
                post.push(v);
                stack.pop();
            }
        }
    }
    let order: Vec<u32> = post.into_iter().rev().collect();
    for (at, &v) in order.iter().enumerate() {
        pos[v as usize] = at as u32;
    }
    let mut bits = vec![0u64; n];
    for (batch, chunk) in starts.chunks(64).enumerate() {
        for &v in &order {
            bits[v as usize] = 0;
        }
        for (i, &s) in chunk.iter().enumerate() {
            bits[s as usize] |= 1 << i;
        }
        loop {
            let mut again = false;
            for &v in &order {
                let b = bits[v as usize];
                if b == 0 {
                    continue;
                }
                for &w in g.succ(v) {
                    let had = bits[w as usize];
                    if had | b != had {
                        bits[w as usize] = had | b;
                        // Already passed: a cycle back to it.
                        again |= pos[w as usize] <= pos[v as usize];
                    }
                }
            }
            if !again {
                break;
            }
        }
        for &v in &order {
            if bits[v as usize] != 0 {
                f(batch * 64, v, bits[v as usize]);
            }
        }
    }
}

/// Result of a dominator computation.
pub struct Dominators {
    /// Immediate dominator of each node; `NONE` when unreachable from the
    /// root. The root is its own immediate dominator.
    pub idom: Vec<u32>,
    /// Reachable nodes in reverse postorder: every node comes after its
    /// immediate dominator.
    pub rpo: Vec<u32>,
}

/// Dominators from a virtual root, node `g.len()`, that points at every node
/// in `starts`. `preds` must be `g.reversed()`; passing it in lets callers
/// that already have it avoid building a second copy of the graph.
///
/// nix-trek uses this for "frees alone": the virtual root points at every
/// GC root's target, and removing root `t` can free only the paths `t`
/// dominates (all of them, when no other root reaches `t`).
pub fn dominators_from(g: &Csr, preds: &Csr, starts: &[u32]) -> Dominators {
    let n = g.len();
    let root = n as u32;
    let mut is_start = vec![false; n];
    for &s in starts {
        is_start[s as usize] = true;
    }
    dominators_with(
        n + 1,
        root,
        |v| if v == root { starts } else { g.succ(v) },
        |v, f| {
            if v != root {
                preds.succ(v).iter().for_each(|&p| f(p));
                if is_start[v as usize] {
                    f(root);
                }
            }
        },
    )
}

/// Immediate dominators with the Cooper–Harvey–Kennedy iterative algorithm
/// ("A Simple, Fast Dominance Algorithm", 2001). Node `v` dominates `w` when
/// every path from `root` to `w` passes through `v`.
fn dominators_with<'a>(
    n: usize,
    root: u32,
    succ: impl Fn(u32) -> &'a [u32],
    for_each_pred: impl Fn(u32, &mut dyn FnMut(u32)),
) -> Dominators {
    // Iterative depth-first search for a postorder.
    let mut post = vec![NONE; n];
    let mut order = Vec::with_capacity(n);
    let mut state = vec![0u8; n]; // 0 new, 1 open, 2 done
    let mut stack: Vec<(u32, usize)> = vec![(root, 0)];
    state[root as usize] = 1;
    while let Some(&mut (v, ref mut i)) = stack.last_mut() {
        let s = succ(v);
        if *i < s.len() {
            let w = s[*i];
            *i += 1;
            if state[w as usize] == 0 {
                state[w as usize] = 1;
                stack.push((w, 0));
            }
        } else {
            state[v as usize] = 2;
            post[v as usize] = order.len() as u32;
            order.push(v);
            stack.pop();
        }
    }
    drop(state);
    let rpo: Vec<u32> = order.iter().rev().copied().collect();
    drop(order);

    let mut idom = vec![NONE; n];
    idom[root as usize] = root;
    let intersect = |idom: &[u32], mut a: u32, mut b: u32| -> u32 {
        while a != b {
            while post[a as usize] < post[b as usize] {
                a = idom[a as usize];
            }
            while post[b as usize] < post[a as usize] {
                b = idom[b as usize];
            }
        }
        a
    };
    // Without a cycle every node's predecessors come before it in reverse
    // postorder, so one pass is exact; only a cycle (an edge back to a
    // node passed already) needs another, until nothing changes.
    let mut changed = true;
    let mut cycle = true;
    while changed && cycle {
        (changed, cycle) = (false, false);
        for &v in rpo.iter().skip(1) {
            let mut new_idom = NONE;
            for_each_pred(v, &mut |p| {
                let at = post[p as usize];
                cycle |= at != NONE && at <= post[v as usize];
                if idom[p as usize] == NONE {
                    return; // unreachable, or not processed yet
                }
                new_idom = if new_idom == NONE {
                    p
                } else {
                    intersect(&idom, p, new_idom)
                };
            });
            if new_idom != NONE && idom[v as usize] != new_idom {
                idom[v as usize] = new_idom;
                changed = true;
            }
        }
    }
    Dominators { idom, rpo }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Dominators from a single real root, to check `dominators_from` against.
    fn dominators(g: &Csr, root: u32) -> Dominators {
        let preds = g.reversed();
        dominators_with(
            g.len(),
            root,
            |v| g.succ(v),
            |v, f| preds.succ(v).iter().for_each(|&p| f(p)),
        )
    }

    #[test]
    fn csr_drops_self_edges_and_duplicates() {
        let g = Csr::from_edges(3, &[(0, 1), (0, 1), (1, 1), (1, 2), (0, 2)]);
        assert_eq!(g.succ(0), &[1, 2]);
        assert_eq!(g.succ(1), &[2]);
        assert_eq!(g.succ(2), &[] as &[u32]);
        assert_eq!(g.edge_count(), 3);
    }

    #[test]
    fn diamond_dominators() {
        // 0 -> 1 -> 3, 0 -> 2 -> 3, 3 -> 4
        let g = Csr::from_edges(5, &[(0, 1), (0, 2), (1, 3), (2, 3), (3, 4)]);
        let d = dominators(&g, 0);
        assert_eq!(d.idom, vec![0, 0, 0, 0, 3]);
    }

    #[test]
    fn unreachable_nodes_have_no_dominator() {
        let g = Csr::from_edges(3, &[(0, 1)]);
        let d = dominators(&g, 0);
        assert_eq!(d.idom[2], NONE);
        assert_eq!(d.rpo, vec![0, 1]);
    }

    #[test]
    fn cycles_are_handled() {
        // keep-derivations + keep-outputs can create 2-cycles.
        let g = Csr::from_edges(4, &[(0, 1), (1, 2), (2, 1), (2, 3)]);
        let d = dominators(&g, 0);
        assert_eq!(d.idom, vec![0, 0, 1, 2]);
    }

    /// Brute force: v dominates w iff w is unreachable from root once v is
    /// removed.
    fn dominates_brute(g: &Csr, root: u32, v: u32, w: u32) -> bool {
        if v == w || v == root {
            return true;
        }
        let n = g.len();
        let mut seen = vec![false; n];
        let mut stack = vec![root];
        seen[root as usize] = true;
        while let Some(x) = stack.pop() {
            for &y in g.succ(x) {
                if y != v && !seen[y as usize] {
                    seen[y as usize] = true;
                    stack.push(y);
                }
            }
        }
        !seen[w as usize]
    }

    #[test]
    fn virtual_root_matches_an_explicit_one() {
        let g = Csr::from_edges(5, &[(0, 2), (1, 2), (2, 3), (3, 4), (1, 4)]);
        let starts = [0, 1];
        let d = dominators_from(&g, &g.reversed(), &starts);
        let aug = Csr::from_edges(6, &[(0, 2), (1, 2), (2, 3), (3, 4), (1, 4), (5, 0), (5, 1)]);
        let e = dominators(&aug, 5);
        assert_eq!(d.idom, e.idom);
    }

    #[test]
    fn reversed_is_sorted_and_complete() {
        let g = Csr::from_edges(4, &[(0, 3), (2, 3), (1, 3), (3, 0)]);
        let r = g.reversed();
        assert_eq!(r.succ(3), &[0, 1, 2]);
        assert_eq!(r.succ(0), &[3]);
        assert_eq!(r.edge_count(), 4);
    }

    #[test]
    fn matches_brute_force_on_random_graphs() {
        let mut seed: u64 = 0x2545_F491_4F6C_DD1D;
        let mut rand = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for _ in 0..200 {
            let n = 2 + (rand() % 12) as usize;
            let m = (rand() % 30) as usize;
            let edges: Vec<(u32, u32)> = (0..m)
                .map(|_| ((rand() % n as u64) as u32, (rand() % n as u64) as u32))
                .collect();
            let g = Csr::from_edges(n, &edges);
            let d = dominators(&g, 0);
            for w in 0..n as u32 {
                if d.idom[w as usize] == NONE {
                    continue;
                }
                // The dominators of w are exactly its idom chain.
                let mut chain = vec![w];
                let mut x = w;
                while x != 0 {
                    x = d.idom[x as usize];
                    chain.push(x);
                }
                for v in 0..n as u32 {
                    if d.idom[v as usize] == NONE {
                        continue;
                    }
                    assert_eq!(
                        chain.contains(&v),
                        dominates_brute(&g, 0, v, w),
                        "graph {edges:?}: does {v} dominate {w}?"
                    );
                }
            }
        }
    }

    #[test]
    fn reach_many_matches_one_walk_per_start() {
        let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut rand = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for _ in 0..300 {
            let n = 1 + (rand() % 40) as usize;
            let m = (rand() % 80) as usize;
            let edges: Vec<(u32, u32)> = (0..m)
                .map(|_| ((rand() % n as u64) as u32, (rand() % n as u64) as u32))
                .collect();
            let g = Csr::from_edges(n, &edges);
            // Over 64 starts, some twice, so that batches and repeats come up.
            let k = (rand() % 150) as usize;
            let starts: Vec<u32> = (0..k).map(|_| (rand() % n as u64) as u32).collect();
            let mut many = vec![vec![false; n]; k];
            reach_many(&g, &starts, |first, v, bits| {
                assert_ne!(bits, 0);
                for i in 0..64 {
                    if bits & (1 << i) != 0 {
                        assert!(!many[first + i][v as usize], "{v} given twice");
                        many[first + i][v as usize] = true;
                    }
                }
            });
            let mut marks = Marks::new(n);
            for (i, &s) in starts.iter().enumerate() {
                let mut one = vec![false; n];
                marks.reach(&g, &[s], |v| one[v as usize] = true);
                assert_eq!(many[i], one, "graph {edges:?}, start {s}");
            }
        }
    }
}
