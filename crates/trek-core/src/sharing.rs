//! The sharing map: shared space grouped by the exact set of roots that keep
//! it.
//!
//! Every live path is reached by some set of holders. Paths reached by one
//! holder are that holder's own (what it frees alone); paths reached by two
//! or more form groups, one per distinct set. Removing every root of a group,
//! and nothing else, lets gc delete it: no other root reaches any of it.
//!
//! Running programs count as one root, "programs running now". Keyed one by
//! one they would split every group by which programs happen to touch which
//! library; together they say what matters: part of this is in use, and stays
//! until those programs exit. `Group::running` lists the programs.

use std::collections::HashMap;

use crate::analysis::Analysis;
use crate::graph::{NONE, reach_many};
use crate::roots::Category;
use crate::store::Snapshot;

/// A set of holders as bits, borrowed from the map's flat arena.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HolderSet<'a> {
    bits: &'a [u64],
}

impl<'a> HolderSet<'a> {
    pub fn contains(&self, h: usize) -> bool {
        self.bits
            .get(h / 64)
            .is_some_and(|w| w & (1 << (h % 64)) != 0)
    }

    pub fn len(&self) -> usize {
        self.bits.iter().map(|w| w.count_ones() as usize).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.bits.iter().all(|&w| w == 0)
    }

    /// The holders, in the holders' order (biggest frees-alone first).
    pub fn iter(&self) -> impl Iterator<Item = usize> + 'a {
        self.bits.iter().enumerate().flat_map(|(i, &w)| {
            (0..64)
                .filter(move |b| w & (1 << b) != 0)
                .map(move |b| i * 64 + b)
        })
    }

    pub fn to_vec(&self) -> Vec<usize> {
        self.iter().collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Group {
    pub bytes: u64,
    pub paths: u32,
    /// Its biggest path, which names it.
    pub biggest: u32,
}

#[derive(Debug, Clone, Default)]
pub struct Sharing {
    /// Groups kept by two or more roots, biggest first.
    pub groups: Vec<Group>,
    /// The group each path belongs to; `NONE` when garbage or kept by one root.
    pub group_of: Vec<u32>,
    pub shared_bytes: u64,
    pub shared_paths: u32,
    /// Bits per group, `words` u64s each: the roots that keep all of it.
    words: usize,
    holder_bits: Vec<u64>,
    /// The running programs that use some of it.
    running_bits: Vec<u64>,
}

impl Sharing {
    /// The roots that keep all of group `g`, running programs aside, in the
    /// holders' order.
    pub fn holders(&self, g: usize) -> HolderSet<'_> {
        HolderSet {
            bits: &self.holder_bits[g * self.words..(g + 1) * self.words],
        }
    }

    /// Running programs that use group `g`. When not empty, every path in
    /// the group is used by at least one of them.
    pub fn running(&self, g: usize) -> HolderSet<'_> {
        HolderSet {
            bits: &self.running_bits[g * self.words..(g + 1) * self.words],
        }
    }

    /// The paths of one group, biggest first.
    pub fn paths(&self, snap: &Snapshot, g: usize) -> Vec<u32> {
        self.biggest(snap, g, usize::MAX)
    }

    /// The `n` biggest paths of one group, biggest first: without sorting
    /// all of a group of thousands to show a few.
    pub fn biggest(&self, snap: &Snapshot, g: usize, n: usize) -> Vec<u32> {
        let mut v: Vec<u32> = (0..self.group_of.len() as u32)
            .filter(|&p| self.group_of[p as usize] == g as u32)
            .collect();
        let key = |&p: &u32| (std::cmp::Reverse(snap.nar_size[p as usize]), p);
        if n < v.len() {
            v.select_nth_unstable_by_key(n, key);
            v.truncate(n);
        }
        v.sort_unstable_by_key(key);
        v
    }

    /// The group kept by exactly these roots (running programs aside), with
    /// or without running programs.
    pub fn find(&self, holders: &[usize], running: bool) -> Option<usize> {
        (0..self.groups.len()).find(|&g| {
            self.running(g).is_empty() != running
                && self.holders(g).iter().eq(holders.iter().copied())
        })
    }
}

/// Whether a holder is only a running program (no generation, result… link).
pub fn is_running(a: &Analysis, h: usize) -> bool {
    a.holders[h].category == Category::RunningPrograms
}

/// A per-holder random key, so a set of holders hashes to a sum.
fn key(i: u64) -> (u64, u32) {
    let mut z = i.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    let mut next = || {
        z = z.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut x = z;
        x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        x ^ (x >> 31)
    };
    (next(), next() as u32)
}

/// A set of roots hashed: 96 bits of sums plus the count. A collision would
/// need two different sets of the same size to agree on both sums.
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
struct SetKey {
    sum: u64,
    xor: u32,
    count: u32,
}

impl SetKey {
    fn add(&mut self, k: (u64, u32)) {
        self.sum = self.sum.wrapping_add(k.0);
        self.xor ^= k.1;
        self.count += 1;
    }
}

pub fn sharing(snap: &Snapshot, a: &Analysis) -> Sharing {
    let n = snap.len();
    let targets: Vec<u32> = a.holders.iter().map(|h| h.target).collect();
    // Per 64 holders (as `reach_many` takes them), which are running
    // programs.
    let mut running_words = vec![0u64; a.holders.len().div_ceil(64)];
    for i in (0..a.holders.len()).filter(|&i| is_running(a, i)) {
        running_words[i / 64] |= 1 << (i % 64);
    }
    let mut groups: Vec<Group> = Vec::new();
    let mut group_of = vec![NONE; n];
    {
        let keys_of: Vec<(u64, u32)> = (0..a.holders.len()).map(|i| key(i as u64 + 1)).collect();
        let mut keys = vec![SetKey::default(); n];
        let mut run = vec![false; n];
        reach_many(&a.gc, &targets, |first, v, bits| {
            let running = running_words[first / 64];
            run[v as usize] |= bits & running != 0;
            let mut others = bits & !running;
            while others != 0 {
                keys[v as usize].add(keys_of[first + others.trailing_zeros() as usize]);
                others &= others - 1;
            }
        });
        let running_key = key(0);
        let mut index: HashMap<SetKey, u32> = HashMap::new();
        for v in 0..n {
            let mut k = keys[v];
            if run[v] {
                k.add(running_key);
            }
            if k.count < 2 {
                continue;
            }
            let g = *index.entry(k).or_insert_with(|| {
                groups.push(Group {
                    bytes: 0,
                    paths: 0,
                    biggest: v as u32,
                });
                groups.len() as u32 - 1
            });
            let gr = &mut groups[g as usize];
            gr.bytes += snap.nar_size[v];
            gr.paths += 1;
            if snap.nar_size[v] > snap.nar_size[gr.biggest as usize] {
                gr.biggest = v as u32;
            }
            group_of[v] = g;
        }
    }

    // Biggest first; renumber group_of to match.
    let mut order: Vec<u32> = (0..groups.len() as u32).collect();
    order.sort_by(|&x, &y| {
        let (gx, gy) = (&groups[x as usize], &groups[y as usize]);
        gy.bytes.cmp(&gx.bytes).then(gx.biggest.cmp(&gy.biggest))
    });
    let mut renum = vec![0u32; groups.len()];
    for (new, &old) in order.iter().enumerate() {
        renum[old as usize] = new as u32;
    }
    for g in group_of.iter_mut() {
        if *g != NONE {
            *g = renum[*g as usize];
        }
    }
    drop(renum);
    let groups: Vec<Group> = order.iter().map(|&o| groups[o as usize]).collect();
    drop(order);

    // Who holds each group: walk every holder again. A root in a group's key
    // reaches all of it, so its biggest path tells; a running program may
    // touch only part of it.
    let words = a.holders.len().div_ceil(64).max(1);
    let mut holder_bits = vec![0u64; groups.len() * words];
    let mut running_bits = vec![0u64; groups.len() * words];
    reach_many(&a.gc, &targets, |first, v, bits| {
        let g = group_of[v as usize];
        if g == NONE {
            return;
        }
        let (w, running) = (first / 64, running_words[first / 64]);
        let at = g as usize * words + w;
        running_bits[at] |= bits & running;
        if groups[g as usize].biggest == v {
            holder_bits[at] |= bits & !running;
        }
    });
    Sharing {
        shared_bytes: groups.iter().map(|g| g.bytes).sum(),
        shared_paths: groups.iter().map(|g| g.paths).sum(),
        groups,
        group_of,
        words,
        holder_bits,
        running_bits,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture;
    use crate::graph::Marks;

    /// The roots that reach `v`, by brute force: (others, running programs).
    fn reachers(a: &Analysis, n: usize, v: u32) -> (Vec<usize>, Vec<usize>) {
        let mut m = Marks::new(n);
        let (mut others, mut running) = (Vec::new(), Vec::new());
        for (i, h) in a.holders.iter().enumerate() {
            let mut hit = false;
            m.reach(&a.gc, &[h.target], |w| hit |= w == v);
            if hit {
                if is_running(a, i) {
                    running.push(i);
                } else {
                    others.push(i);
                }
            }
        }
        (others, running)
    }

    fn check(snap: &Snapshot, a: &Analysis) {
        let s = sharing(snap, a);
        let n = snap.len();
        let mut running_of: Vec<Vec<usize>> = vec![Vec::new(); s.groups.len()];
        for v in 0..n as u32 {
            let (others, running) = reachers(a, n, v);
            let count = others.len() + usize::from(!running.is_empty());
            match s.group_of[v as usize] {
                NONE => assert!(
                    count < 2,
                    "path {v} kept by {others:?} {running:?} has no group"
                ),
                g => {
                    let g = g as usize;
                    assert_eq!(s.holders(g).to_vec(), others, "path {v}");
                    assert_eq!(s.running(g).is_empty(), running.is_empty(), "path {v}");
                    running_of[g].extend(running);
                }
            }
        }
        for (i, g) in s.groups.iter().enumerate() {
            let mut r = std::mem::take(&mut running_of[i]);
            r.sort_unstable();
            r.dedup();
            let (hs, run) = (s.holders(i), s.running(i));
            assert_eq!(run.to_vec(), r, "running programs of group {i}");
            assert_eq!(hs.len(), hs.to_vec().len());
            assert!(hs.len() + usize::from(!run.is_empty()) >= 2);
            assert_eq!(s.find(&hs.to_vec(), !run.is_empty()), Some(i));
            let paths = s.paths(snap, i);
            for n in 0..=paths.len() + 1 {
                let some = &paths[..n.min(paths.len())];
                assert_eq!(s.biggest(snap, i, n), some, "group {i}, {n} biggest");
            }
            assert_eq!(paths.len() as u32, g.paths);
            assert_eq!(paths[0], g.biggest);
            let b: u64 = paths.iter().map(|&p| snap.nar_size[p as usize]).sum();
            assert_eq!(b, g.bytes);
        }
        assert!(s.groups.windows(2).all(|w| w[0].bytes >= w[1].bytes));
        // Kept by one root is exactly what that root frees alone.
        let single: u64 = (0..n)
            .filter(|&v| a.mask[v] != 0 && s.group_of[v] == NONE)
            .map(|v| snap.nar_size[v])
            .sum();
        assert_eq!(single + s.shared_bytes + a.garbage_bytes, a.total_bytes);
    }

    #[test]
    fn groups_match_brute_force_on_the_fixture() {
        let l = fixture::loaded();
        check(&l.snapshot, &l.analysis);
        assert!(!sharing(&l.snapshot, &l.analysis).groups.is_empty());
    }

    /// Random stores with cycles, and roots on random paths: some nested
    /// inside others, some holding each other.
    fn random_loaded(seed: u64, n: usize, most_roots: usize) -> crate::load::Loaded {
        let mut x = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let mut next = move || {
            x = x
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (x >> 33) as usize
        };
        let name = |i: usize| format!("{:032}-p{i}", i);
        let raw = (0..n)
            .map(|i| {
                let k = next() % 3;
                crate::store::RawPath {
                    came_from: Default::default(),
                    name: name(i),
                    nar_size: 1 + (next() % 1000) as u64,
                    registration_time: 0,
                    deriver: None,
                    references: (0..k).map(|_| name(next() % n)).collect(),
                }
            })
            .collect();
        let snap = Snapshot::from_raw(raw, &[]);
        let ctx = crate::roots::Context::default();
        let roots = (0..1 + next() % most_roots)
            .map(|r| {
                let link = if r % 2 == 0 {
                    format!("/homes/alice/r{r}/result")
                } else {
                    format!("/proc/{r}/exe")
                };
                crate::roots::classify(&link, format!("/nix/store/{}", name(next() % n)), &ctx)
            })
            .collect();
        crate::load::Loaded::from_parts(snap, roots, fixture::system())
    }

    #[test]
    fn groups_match_brute_force_on_random_stores() {
        let (mut with_running, mut groups) = (0, 0);
        for seed in 0..200 {
            let l = random_loaded(seed, 30, 6);
            check(&l.snapshot, &l.analysis);
            let s = sharing(&l.snapshot, &l.analysis);
            groups += s.groups.len();
            with_running += (0..s.groups.len())
                .filter(|&g| !s.running(g).is_empty())
                .count();
        }
        // The cases worth testing do come up.
        assert!(
            groups > 50 && with_running > 10,
            "{groups} groups, {with_running} with running programs"
        );
    }

    /// Roots are taken 64 at a time, a bit each: past 64 the second word
    /// of every group's bits must say the same as the first does.
    #[test]
    fn groups_match_brute_force_past_64_roots() {
        let mut most = 0;
        for seed in 0..8 {
            let l = random_loaded(seed, 300, 200);
            most = most.max(l.analysis.holders.len());
            check(&l.snapshot, &l.analysis);
        }
        assert!(most > 128, "{most} holders at most");
    }
}
