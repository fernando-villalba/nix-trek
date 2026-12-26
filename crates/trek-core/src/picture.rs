//! What a drawn graph of the sharing map shows (`together --dot`, `needs
//! --dot`): which boxes, which arrows, and what each says. The CLI only
//! lays it out as DOT, for Graphviz to draw.
//!
//! The boxes are the roots and the groups of paths several roots keep
//! (`sharing`); every live path is in one box, its root's when one root
//! alone keeps it. An arrow is a reference: A → B when something in A
//! refers to something in B, so B can't go while A stays. Arrows that
//! another way already implies are left out (a transitive reduction), and
//! which roots keep a group is in its label, as
//! `together` names it: an arrow from every root that keeps it would draw
//! a group the whole system needs with twenty arrows.
//!
//! What keeps a picture of a store legible:
//!
//! - **A profile is one box,** all its generations' own paths in it.
//! - **Only the biggest groups,** by count (`--top`) or size
//!   (`--bigger-than`), and, when some are left out, the roots that keep at
//!   least as much alone; the rest are one box each, saying how many and
//!   how much, so the picture's sizes still add up to the store's. An arrow
//!   through a box left out is drawn straight to where it leads.
//!
//! `needs --dot` draws one path's closure the same way: the path, its
//! direct dependencies as the roots (each with what only it needs), and the
//! groups several of them need. A dependency others need too is drawn only
//! in its group, which names it; when that group is past the cut, it is
//! counted with the dependencies left out.

use std::collections::HashSet;

use crate::format::{bytes, count, plural};
use crate::graph::{Marks, NONE};
use crate::load::Loaded;
use crate::sharing::{RUNNING, Sharing, Within};

/// What a box is, as its shape says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// A profile's generations, as one box (`◉`).
    Generations,
    /// A root that isn't a generation (`◆`): a result link, a dev shell.
    Root,
    /// Running programs, as one root.
    Running,
    /// A store path (`●`): what `needs` draws, and its dependencies.
    Path,
    /// A group of paths (`■`).
    Group,
    /// Garbage: what nothing keeps.
    Garbage,
}

/// What a box's colour says, as it does everywhere in nix-trek.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum State {
    /// Held by a root.
    Kept,
    /// Held by two or more kinds of root.
    Shared,
    Garbage,
    /// In use now: running programs.
    Current,
    /// A root that frees nothing alone.
    Idle,
    /// No state read (a closure, drawn without the roots).
    Plain,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub kind: Kind,
    pub state: State,
    /// Several boxes folded into one: drawn dashed, with no arrows.
    pub folded: bool,
    /// Its first line names it; the rest say how much.
    pub lines: Vec<String>,
    /// What it holds, in bytes, for a face to draw bigger as bigger: what a
    /// group holds, what a root frees alone, what a dependency adds.
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edge {
    pub from: usize,
    pub to: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    pub title: String,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    /// Under the title: how to read it, and what was left out.
    pub notes: Vec<String>,
    /// The key: one box per shape, colour and border the picture draws,
    /// saying what it means, so a picture passed on alone still reads.
    pub legend: Vec<Node>,
}

/// Which picture a key is for: the same shape means a root's keeping in
/// one and a dependency's needing in the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Of {
    Together,
    Needs,
}

/// The size from which a border is drawn clearly thicker than the
/// thinnest: below it, every box looks the same and the key leaves size
/// out.
const SIZED: u64 = 10 << 20;

/// The key to `nodes`: a row for each shape (drawn plain), each colour
/// and the dashed border (each drawn on a shape that has it, a box of
/// paths when one does, so the key shows it as it is), and a thick
/// border if anything is big enough to draw thicker. Running programs
/// are drawn as a root, garbage as a box of paths, so neither shape gets
/// a row of its own; their colours do.
fn legend(nodes: &[Node], of: Of) -> Vec<Node> {
    let has = |f: &dyn Fn(&Node) -> bool| nodes.iter().any(f);
    let row = |kind, state, folded, bytes, words: &str| Node {
        kind,
        state,
        folded,
        lines: vec![words.to_string()],
        bytes,
    };
    // The shape a colour or a dashed border is shown on: a box's, if a
    // box has it, else the first that does.
    let shape_of = |f: &dyn Fn(&Node) -> bool| {
        let boxed = nodes
            .iter()
            .find(|n| f(n) && matches!(n.kind, Kind::Group | Kind::Garbage));
        boxed
            .or_else(|| nodes.iter().find(|n| f(n)))
            .map(|n| n.kind)
    };
    let mut key = vec![];
    if has(&|n| n.kind == Kind::Generations) {
        key.push(row(
            Kind::Generations,
            State::Plain,
            false,
            0,
            "a profile's generations, as one root",
        ));
    }
    if has(&|n| matches!(n.kind, Kind::Root | Kind::Running)) {
        key.push(row(
            Kind::Root,
            State::Plain,
            false,
            0,
            "a root: a result link, a dev shell, running programs",
        ));
    }
    if has(&|n| n.kind == Kind::Path) {
        key.push(row(
            Kind::Path,
            State::Plain,
            false,
            0,
            "the path, and each direct dependency that adds something",
        ));
    }
    if has(&|n| matches!(n.kind, Kind::Group | Kind::Garbage)) {
        let words = match of {
            Of::Together => "paths that go together, when every root named goes",
            Of::Needs => "paths that several dependencies need",
        };
        key.push(row(Kind::Group, State::Plain, false, 0, words));
    }
    if let Some(kind) = shape_of(&|n| n.folded) {
        key.push(row(
            kind,
            State::Plain,
            true,
            0,
            "dashed: the smaller ones, folded into one",
        ));
    }
    for (state, words) in [
        (
            State::Kept,
            "kept by one kind of root; a root that frees something alone",
        ),
        (State::Shared, "kept by several kinds of root"),
        (State::Idle, "a root that frees nothing alone"),
        (
            State::Current,
            "running programs: what they use goes when they exit",
        ),
        (State::Garbage, "garbage: nothing keeps it"),
    ] {
        if let Some(kind) = shape_of(&|n| n.state == state) {
            key.push(row(kind, state, false, 0, words));
        }
    }
    let most = nodes.iter().map(|n| n.bytes).max().unwrap_or(0);
    if most >= SIZED {
        key.push(row(
            Kind::Group,
            State::Plain,
            false,
            most,
            "a thicker border holds more",
        ));
    }
    key
}

/// Which groups to draw: the `top` biggest, of at least `bigger_than`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cut {
    pub top: Option<usize>,
    pub bigger_than: u64,
}

impl Cut {
    /// Without `--top`, `--bigger-than` or `--all`: what Graphviz still
    /// lays out legibly.
    pub const DEFAULT_TOP: usize = 25;

    /// The cut the flags ask for: `--all` draws everything (the CLI
    /// refuses it beside the other two); `--bigger-than` alone, everything
    /// that big, however many.
    pub fn from_flags(top: Option<usize>, bigger_than: Option<u64>, all: bool) -> Cut {
        match all {
            true => Cut {
                top: None,
                bigger_than: 0,
            },
            false => Cut {
                top: match (top, bigger_than) {
                    (Some(n), _) => Some(n),
                    (None, Some(_)) => None,
                    (None, None) => Some(Cut::DEFAULT_TOP),
                },
                bigger_than: bigger_than.unwrap_or(0),
            },
        }
    }

    /// Of sizes biggest first, how many are drawn.
    fn keep(&self, sizes: impl Iterator<Item = u64>) -> usize {
        let fits = sizes.take_while(|&b| b >= self.bigger_than).count();
        self.top.map_or(fits, |t| fits.min(t))
    }

    /// The least a root (a dependency) keeps alone to be drawn on its own,
    /// of `groups` groups with `shown` drawn: when none was left out,
    /// nothing; else as much as the smallest group drawn, or `bigger_than`.
    fn floor(&self, groups: &[crate::sharing::Group], shown: usize) -> u64 {
        if shown == groups.len() {
            return 0;
        }
        let smallest = shown.checked_sub(1).map_or(0, |i| groups[i].bytes);
        smallest.max(self.bigger_than).max(1)
    }

    /// What the note under the title says when groups were left out.
    fn note(&self, shown: usize, groups: usize, whose: &str) -> String {
        match shown {
            0 => format!(
                "None of the {} groups that several {whose} is that big; all are in one box ({}).",
                count(groups as u64),
                self.more()
            ),
            _ => format!(
                "The {} biggest of {} groups that several {whose}; {}.",
                count(shown as u64),
                count(groups as u64),
                self.more()
            ),
        }
    }

    /// How to get the rest, said when some weren't drawn.
    fn more(&self) -> &'static str {
        match (self.top, self.bigger_than) {
            (Some(_), 0) => "--top <n> for more, --all for all of them",
            _ => "--all for all of them",
        }
    }
}

/// The arrows between the boxes drawn. `succ` is the graph of every box,
/// drawn or not; `shown[b]` is box `b`'s node, if drawn. A drawn box gets
/// an arrow to each drawn box it reaches through boxes not drawn, and then
/// none that another arrow's way already implies.
fn arrows(succ: &[Vec<u32>], shown: &[usize]) -> Vec<Edge> {
    let nodes = shown.iter().filter(|&&s| s != usize::MAX).count();
    let mut direct: Vec<Vec<usize>> = vec![vec![]; nodes];
    let mut seen = vec![usize::MAX; succ.len()];
    for b in 0..succ.len() {
        let from = shown[b];
        if from == usize::MAX {
            continue;
        }
        let mut stack: Vec<u32> = succ[b].clone();
        while let Some(c) = stack.pop() {
            if seen[c as usize] == b {
                continue;
            }
            seen[c as usize] = b;
            match shown[c as usize] {
                usize::MAX => stack.extend(&succ[c as usize]),
                to if to != from => direct[from].push(to),
                _ => {}
            }
        }
    }
    for d in direct.iter_mut() {
        d.sort_unstable();
        d.dedup();
    }
    // What each node reaches, worked out once: an arrow u → v goes when
    // one of u's other arrows leads to v.
    let words = nodes.div_ceil(64).max(1);
    let mut reach = vec![0u64; nodes * words];
    for u in 0..nodes {
        let mut stack: Vec<usize> = direct[u].clone();
        while let Some(x) = stack.pop() {
            let (w, bit) = (u * words + x / 64, 1u64 << (x % 64));
            if reach[w] & bit == 0 {
                reach[w] |= bit;
                stack.extend(&direct[x]);
            }
        }
    }
    let reaches = |u: usize, v: usize| reach[u * words + v / 64] & (1 << (v % 64)) != 0;
    let mut edges = vec![];
    for u in 0..nodes {
        for &v in &direct[u] {
            if !direct[u].iter().any(|&w| w != v && reaches(w, v)) {
                edges.push(Edge { from: u, to: v });
            }
        }
    }
    edges
}

/// Most roots (dependencies) drawn for one group nothing else leads to:
/// past this its label says who keeps it, and it stands alone.
const MOST_FOR_ONE: usize = 6;

/// The nodes and arrows for the boxes `drawn`, in `order` (every box, in
/// the order they're drawn). A group drawn that no arrow would reach, its
/// keepers all left out, brings them in (up to `MOST_FOR_ONE`): a box
/// floating alone says nothing of what keeps it. `keepers_of(b)` are the
/// boxes that keep group box `b`.
fn layout(
    succ: &[Vec<u32>],
    order: &[usize],
    drawn: &mut [bool],
    groups: std::ops::Range<usize>,
    keepers_of: impl Fn(usize) -> Vec<usize>,
) -> (Vec<usize>, Vec<Edge>) {
    let place = |drawn: &[bool]| {
        let mut node_of = vec![usize::MAX; succ.len()];
        for (n, &b) in order.iter().filter(|&&b| drawn[b]).enumerate() {
            node_of[b] = n;
        }
        let edges = arrows(succ, &node_of);
        (node_of, edges)
    };
    let (node_of, edges) = place(drawn);
    let mut more = false;
    for b in groups {
        if !drawn[b] || edges.iter().any(|e| e.to == node_of[b]) {
            continue;
        }
        let ks = keepers_of(b);
        if ks.len() <= MOST_FOR_ONE {
            for k in ks {
                more |= !drawn[k];
                drawn[k] = true;
            }
        }
    }
    match more {
        true => place(drawn),
        false => (node_of, edges),
    }
}

/// Who keeps what, folded as the module says.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Keeper {
    /// By the profile's path: two profiles of one name are still two.
    Profile(String),
    Running,
    Holder(usize),
}

struct KeeperBox {
    kind: Keeper,
    who: String,
    gens: Vec<u32>,
    holders: usize,
    alone: u64,
    alone_paths: u32,
}

/// `together --dot`: the roots, the groups they keep together, and the
/// references between them.
pub fn together(l: &Loaded, sh: &Sharing, cut: Cut) -> Picture {
    let few = few_paths(l, sh);
    let a = &l.analysis;
    let s = &l.snapshot;
    // Every keeper, with what its roots free alone; and each holder's.
    let mut keepers: Vec<KeeperBox> = Vec::new();
    let mut keeper_of = vec![usize::MAX; a.holders.len()];
    for h in 0..a.holders.len() {
        let (k, who, generations) = if crate::sharing::is_running(a, h) {
            (Keeper::Running, "running programs".to_string(), vec![])
        } else {
            let held = crate::report::generations_held(l, h);
            match held.first() {
                // In two profiles (rare): drawn with the first.
                Some((path, who, _)) => (
                    Keeper::Profile(path.clone()),
                    who.clone(),
                    held.iter()
                        .filter(|(p, _, _)| p == path)
                        .map(|x| x.2)
                        .collect(),
                ),
                None => (
                    Keeper::Holder(h),
                    crate::report::describe_holder(l, h),
                    vec![],
                ),
            }
        };
        let i = match keepers.iter().position(|x| x.kind == k) {
            Some(i) => i,
            None => {
                keepers.push(KeeperBox {
                    kind: k,
                    who,
                    gens: vec![],
                    holders: 0,
                    alone: 0,
                    alone_paths: 0,
                });
                keepers.len() - 1
            }
        };
        let kb = &mut keepers[i];
        kb.gens.extend(generations);
        kb.holders += 1;
        keeper_of[h] = i;
    }
    let running = keepers.iter().position(|k| k.kind == Keeper::Running);

    // Boxes: the keepers, then the groups. Each live path's box.
    let kn = keepers.len();
    let box_of = |v: usize| -> u32 {
        match (sh.group_of[v], sh.alone_of[v]) {
            (g, _) if g != NONE => (kn + g as usize) as u32,
            (_, RUNNING) => running.map_or(NONE, |r| r as u32),
            (_, h) if h != NONE => keeper_of[h as usize] as u32,
            _ => NONE,
        }
    };
    let total = kn + sh.groups.len();
    let mut succ: Vec<HashSet<u32>> = vec![HashSet::new(); total];
    for v in 0..s.len() {
        let from = box_of(v);
        if from == NONE {
            continue;
        }
        // What a keeper's box holds is what its roots alone keep: the
        // paths in it, as drawn (running programs' too, which no one
        // program frees alone).
        if (from as usize) < kn {
            let kb = &mut keepers[from as usize];
            kb.alone += s.nar_size[v];
            kb.alone_paths += 1;
        }
        for &w in a.gc.succ(v as u32) {
            let to = box_of(w as usize);
            if to != NONE && to != from {
                succ[from as usize].insert(to);
            }
        }
    }
    // A root points at its target, which other roots may keep too.
    for (h, holder) in a.holders.iter().enumerate() {
        let (from, to) = (keeper_of[h] as u32, box_of(holder.target as usize));
        if to != NONE && to != from {
            succ[from as usize].insert(to);
        }
    }
    let succ: Vec<Vec<u32>> = succ
        .into_iter()
        .map(|x| {
            let mut v: Vec<u32> = x.into_iter().collect();
            v.sort_unstable();
            v
        })
        .collect();

    let shown = cut.keep(sh.groups.iter().map(|g| g.bytes));
    let floor = cut.floor(&sh.groups, shown);
    let mut order: Vec<usize> = (0..kn).collect();
    order.sort_by_key(|&i| (std::cmp::Reverse(keepers[i].alone), i));
    order.extend(kn..kn + shown);
    let mut drawn = vec![false; total];
    for &b in &order {
        drawn[b] = b >= kn || keepers[b].alone >= floor;
    }
    let keepers_of = |b: usize| -> Vec<usize> {
        let g = b - kn;
        let mut ks: Vec<usize> = sh.holders(g).iter().map(|h| keeper_of[h]).collect();
        if !sh.running(g).is_empty() {
            ks.extend(running);
        }
        ks.sort_unstable();
        ks.dedup();
        ks
    };
    let (node_of, edges) = layout(&succ, &order, &mut drawn, kn..kn + shown, keepers_of);
    let left: Vec<usize> = order
        .iter()
        .copied()
        .filter(|&b| b < kn && !drawn[b])
        .collect();

    let mut p = Picture {
        title: "What keeps the store: its roots, and what they keep together".into(),
        nodes: vec![],
        edges,
        notes: vec![
            "A box of paths goes when every root its label names does. An arrow: something in one refers to something in the other, so the second stays while the first does.".into(),
        ],
        legend: vec![],
    };
    for &b in order.iter().filter(|&&b| drawn[b]) {
        debug_assert_eq!(node_of[b], p.nodes.len());
        if b < kn {
            p.nodes.push(keeper_node(&keepers[b]));
            continue;
        }
        let g = b - kn;
        let gr = &sh.groups[g];
        // Its state in a word too, so it reads without colour.
        let state = crate::report::group_state(l, gr);
        let mut lines = group_called(l, gr, &few[g]);
        lines.extend([format!(
            "{} · {} · {state}",
            bytes(gr.bytes),
            plural(gr.paths as u64, "path", "paths")
        )]);
        lines.extend(wrap_plus(&crate::report::describe_group(l, sh, g), 44));
        p.nodes.push(Node {
            kind: Kind::Group,
            state: match state {
                "shared" => State::Shared,
                _ => State::Kept,
            },
            folded: false,
            bytes: gr.bytes,
            lines,
        });
    }

    if !left.is_empty() {
        let b: u64 = left.iter().map(|&i| keepers[i].alone).sum();
        let n: u32 = left.iter().map(|&i| keepers[i].alone_paths).sum();
        // Roots, not boxes: a profile folded away counts its generations.
        let roots: usize = left.iter().map(|&i| keepers[i].holders).sum();
        p.nodes.push(Node {
            kind: Kind::Root,
            state: if b == 0 { State::Idle } else { State::Kept },
            folded: true,
            bytes: b,
            lines: vec![
                plural(roots as u64, "more root", "more roots"),
                frees_alone(b, n, roots > 1),
            ],
        });
    }
    if shown < sh.groups.len() {
        let rest = &sh.groups[shown..];
        let b: u64 = rest.iter().map(|g| g.bytes).sum();
        let n: u64 = rest.iter().map(|g| g.paths as u64).sum();
        p.nodes.push(Node {
            kind: Kind::Group,
            state: State::Kept,
            folded: true,
            bytes: b,
            lines: vec![
                plural(rest.len() as u64, "smaller group", "smaller groups"),
                format!("{} · {}", bytes(b), plural(n, "path", "paths")),
            ],
        });
        p.notes.push(cut.note(shown, sh.groups.len(), "roots keep"));
    }
    if a.garbage_bytes > 0 {
        p.nodes.push(Node {
            kind: Kind::Garbage,
            state: State::Garbage,
            folded: false,
            bytes: a.garbage_bytes,
            lines: vec![
                "garbage: nothing keeps it".into(),
                format!(
                    "{} · {}",
                    bytes(a.garbage_bytes),
                    plural(a.garbage_paths as u64, "path", "paths")
                ),
            ],
        });
    }
    p.legend = legend(&p.nodes, Of::Together);
    p
}

fn keeper_node(kb: &KeeperBox) -> Node {
    let state = match kb.kind {
        Keeper::Running => State::Current,
        _ if kb.alone == 0 => State::Idle,
        _ => State::Kept,
    };
    let (kind, lines) = match kb.kind {
        Keeper::Profile(_) => {
            let mut gens = kb.gens.clone();
            gens.sort_unstable();
            gens.dedup();
            let which = match gens.len() {
                1 => format!("generation {}", gens[0]),
                _ => format!("generations {}", crate::report::runs(gens.clone())),
            };
            (
                Kind::Generations,
                vec![
                    format!("{}, {which}", kb.who),
                    frees_alone(kb.alone, kb.alone_paths, gens.len() > 1),
                ],
            )
        }
        Keeper::Running => (
            Kind::Running,
            vec![
                format!(
                    "running programs ({})",
                    plural(kb.holders as u64, "path", "paths")
                ),
                match kb.alone {
                    0 => "use nothing no root keeps".into(),
                    b => format!(
                        "{} no root keeps: it goes when they exit ({})",
                        bytes(b),
                        plural(kb.alone_paths as u64, "path", "paths")
                    ),
                },
            ],
        ),
        Keeper::Holder(_) => (
            Kind::Root,
            vec![kb.who.clone(), frees_alone(kb.alone, kb.alone_paths, false)],
        ),
    };
    Node {
        kind,
        state,
        folded: false,
        bytes: kb.alone,
        lines,
    }
}

/// "frees 8.5 MiB alone"; of several (a profile's generations), what one
/// of them alone keeps, summed: what deleting each frees, the groups apart.
fn frees_alone(b: u64, paths: u32, several: bool) -> String {
    let n = plural(paths as u64, "path", "paths");
    match (b, several) {
        (0, false) => "frees nothing alone".into(),
        (0, true) => "none frees anything alone".into(),
        (_, false) => format!("frees {} alone ({n})", bytes(b)),
        (_, true) => format!("{} that only one of them keeps ({n})", bytes(b)),
    }
}

/// "system 1–4, 6 + your profile 1–6 + dev shell" on lines of about
/// `width`, broken after a "+".
fn wrap_plus(s: &str, width: usize) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for part in s.split(" + ") {
        match out.last_mut() {
            Some(line) if line.chars().count() + 3 + part.chars().count() <= width => {
                line.push_str(" + ");
                line.push_str(part);
            }
            Some(line) => {
                line.push_str(" +");
                out.push(part.to_string());
            }
            None => out.push(part.to_string()),
        }
    }
    out
}

/// `needs --dot`: a path, its direct dependencies, the groups several of
/// them need, and the references between them.
pub fn needs(l: &Loaded, path: u32, w: &Within, cut: Cut) -> Picture {
    let s = &l.snapshot;
    let sh = &w.sharing;
    let few = few_paths(l, sh);
    // Boxes: the path, its dependencies, then the groups.
    let dn = w.deps.len();
    let box_of = |v: u32| -> u32 {
        if v == path {
            return 0;
        }
        match (sh.group_of[v as usize], sh.alone_of[v as usize]) {
            (g, _) if g != NONE => (1 + dn + g as usize) as u32,
            (_, d) if d != NONE && d != RUNNING => 1 + d,
            _ => NONE,
        }
    };
    let total = 1 + dn + sh.groups.len();
    let mut succ: Vec<HashSet<u32>> = vec![HashSet::new(); total];
    let (mut closure_bytes, mut closure_paths) = (0u64, 0u32);
    let mut all = vec![];
    Marks::new(s.len()).reach(&s.refs, &[path], |v| all.push(v));
    // The path refers to each dependency: to its own box when it adds
    // something, else to the group its path is in, which names it. A
    // dependency adds nothing exactly when others need its path too, so
    // a box of its own would say nothing its group doesn't, and draw that
    // path twice.
    let shared = |i: usize| sh.group_of[w.deps[i] as usize] != NONE;
    let mut direct: Vec<Vec<u32>> = vec![vec![]; sh.groups.len()];
    for (i, &d) in w.deps.iter().enumerate() {
        succ[0].insert(box_of(d));
        if shared(i) {
            direct[sh.group_of[d as usize] as usize].push(d);
        }
    }
    for &v in &all {
        closure_bytes += s.nar_size[v as usize];
        closure_paths += 1;
        let from = box_of(v);
        for &x in s.refs.succ(v) {
            let to = box_of(x);
            // Nothing points back at the path: that would be a reference
            // cycle, which Nix allows no path but to itself.
            if from != NONE && to != NONE && to != from && to != 0 {
                succ[from as usize].insert(to);
            }
        }
    }
    let succ: Vec<Vec<u32>> = succ
        .into_iter()
        .map(|x| {
            let mut v: Vec<u32> = x.into_iter().collect();
            v.sort_unstable();
            v
        })
        .collect();

    let shown = cut.keep(sh.groups.iter().map(|g| g.bytes));
    let floor = cut.floor(&sh.groups, shown);
    let mut p = Picture {
        title: format!(
            "What {} needs, and what its dependencies share",
            s.display_name(path)
        ),
        nodes: vec![],
        edges: vec![],
        notes: vec![
            "Each dependency says what the path would stop needing without it. A box of paths goes only when every dependency its label counts does. An arrow: something in one refers to something in the other.".into(),
        ],
        legend: vec![],
    };
    let mut order: Vec<usize> = (0..1 + dn).collect();
    order.extend(1 + dn..1 + dn + shown);
    let mut drawn = vec![false; total];
    for &b in &order {
        drawn[b] = b == 0 || b > dn || (!shared(b - 1) && w.alone[b - 1].0 >= floor);
    }
    let keepers_of = |b: usize| -> Vec<usize> {
        sh.holders(b - 1 - dn)
            .iter()
            .filter(|&d| !shared(d))
            .map(|d| 1 + d)
            .collect()
    };
    let (node_of, edges) = layout(
        &succ,
        &order,
        &mut drawn,
        1 + dn..1 + dn + shown,
        keepers_of,
    );
    p.edges = edges;
    // Left out: a dependency that adds too little to draw, or one others
    // need whose group is past the cut, so no box names it.
    let named = |i: usize| shared(i) && drawn[1 + dn + sh.group_of[w.deps[i] as usize] as usize];
    let left: Vec<usize> = (0..dn).filter(|&i| !drawn[1 + i] && !named(i)).collect();
    for &b in order.iter().filter(|&&b| drawn[b]) {
        debug_assert_eq!(node_of[b], p.nodes.len());
        if b == 0 {
            p.nodes.push(Node {
                kind: Kind::Path,
                state: State::Plain,
                folded: false,
                bytes: closure_bytes,
                lines: vec![
                    s.display_name(path).to_string(),
                    format!(
                        "{} with all it needs ({})",
                        bytes(closure_bytes),
                        plural(closure_paths as u64, "path", "paths")
                    ),
                    format!("{} itself", bytes(s.nar_size[path as usize])),
                ],
            });
        } else if b <= dn {
            let (bb, n) = w.alone[b - 1];
            p.nodes.push(Node {
                kind: Kind::Path,
                state: State::Plain,
                folded: false,
                bytes: bb,
                lines: vec![s.display_name(w.deps[b - 1]).to_string(), adds(bb, n)],
            });
        } else {
            let g = b - 1 - dn;
            let gr = &sh.groups[g];
            let by = sh.holders(g).len();
            let mut lines = group_called(l, gr, &few[g]);
            lines.extend([
                format!(
                    "{} · {}",
                    bytes(gr.bytes),
                    plural(gr.paths as u64, "path", "paths")
                ),
                match by == dn {
                    true => "every dependency needs it".into(),
                    false => format!("{by} of the {dn} dependencies need it"),
                },
            ]);
            if !direct[g].is_empty() {
                let names: Vec<String> = direct[g]
                    .iter()
                    .map(|&d| crate::report::called(l, d))
                    .collect();
                let said = format!(
                    "{} uses directly: {}",
                    s.display_name(path),
                    names.join(" + ")
                );
                lines.extend(wrap_plus(&said, 44));
            }
            p.nodes.push(Node {
                kind: Kind::Group,
                state: State::Plain,
                folded: false,
                bytes: gr.bytes,
                lines,
            });
        }
    }
    if !left.is_empty() {
        let (b, n) = left
            .iter()
            .map(|&i| w.alone[i])
            .fold((0u64, 0u32), |x, y| (x.0 + y.0, x.1 + y.1));
        p.nodes.push(Node {
            kind: Kind::Path,
            state: State::Plain,
            folded: true,
            bytes: b,
            lines: vec![
                plural(left.len() as u64, "more dependency", "more dependencies"),
                match b {
                    0 => "none adds anything alone".into(),
                    _ => format!(
                        "{} that only one of them needs ({})",
                        bytes(b),
                        plural(n as u64, "path", "paths")
                    ),
                },
            ],
        });
    }
    if shown < sh.groups.len() {
        let rest = &sh.groups[shown..];
        let b: u64 = rest.iter().map(|g| g.bytes).sum();
        let n: u64 = rest.iter().map(|g| g.paths as u64).sum();
        p.nodes.push(Node {
            kind: Kind::Group,
            state: State::Plain,
            folded: true,
            bytes: b,
            lines: vec![
                plural(rest.len() as u64, "smaller group", "smaller groups"),
                format!("{} · {}", bytes(b), plural(n, "path", "paths")),
            ],
        });
        p.notes
            .push(cut.note(shown, sh.groups.len(), "dependencies need"));
    }
    p.legend = legend(&p.nodes, Of::Needs);
    p
}

/// A group by its paths: all of them when there are at most `NAMED`,
/// biggest first, else its biggest and how many more ("perl-5.40.0 and
/// 22 more"). Lines of about 44 characters.
fn group_called(l: &Loaded, g: &crate::sharing::Group, few: &[u32]) -> Vec<String> {
    match few.is_empty() {
        true => vec![match g.paths {
            1 => crate::report::called(l, g.biggest),
            n => format!(
                "{} and {} more",
                crate::report::called(l, g.biggest),
                count(n as u64 - 1)
            ),
        }],
        false => {
            let names: Vec<String> = few.iter().map(|&v| crate::report::called(l, v)).collect();
            wrap_plus(&names.join(" + "), 44)
        }
    }
}

/// So few paths that a box names them all: more lines than this crowd
/// the picture, and a box of thousands could never.
const NAMED: u32 = 4;

/// The paths of each group of at most `NAMED`, biggest first; empty for a
/// bigger one. One pass over the paths.
fn few_paths(l: &Loaded, sh: &crate::sharing::Sharing) -> Vec<Vec<u32>> {
    let s = &l.snapshot;
    let mut few: Vec<Vec<u32>> = vec![vec![]; sh.groups.len()];
    for (v, &g) in sh.group_of.iter().enumerate() {
        if g != NONE && sh.groups[g as usize].paths <= NAMED {
            few[g as usize].push(v as u32);
        }
    }
    for f in &mut few {
        f.sort_by_key(|&v| std::cmp::Reverse(s.nar_size[v as usize]));
    }
    few
}

fn adds(b: u64, n: u32) -> String {
    match b {
        0 => "adds nothing".into(),
        _ => format!("adds {} ({})", bytes(b), plural(n as u64, "path", "paths")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture;
    use crate::sharing::{sharing, tests::random_loaded, within};

    /// Through a box not drawn, an arrow goes straight to where it leads;
    /// and one another way implies goes.
    #[test]
    fn arrows_skip_what_isnt_drawn_and_what_is_implied() {
        // 0 → 1 → 2, 1 not drawn: 0 → 2.
        let succ = vec![vec![1], vec![2], vec![]];
        let e = arrows(&succ, &[0, usize::MAX, 1]);
        assert_eq!(e, [Edge { from: 0, to: 1 }]);
        // 0 → 1 → 2 and 0 → 2, all drawn: 0 → 2 goes.
        let succ = vec![vec![1, 2], vec![2], vec![]];
        let e = arrows(&succ, &[0, 1, 2]);
        assert_eq!(e, [Edge { from: 0, to: 1 }, Edge { from: 1, to: 2 }]);
        // A cycle through boxes not drawn ends.
        let succ = vec![vec![1], vec![2], vec![1, 3], vec![]];
        let e = arrows(&succ, &[0, usize::MAX, usize::MAX, 1]);
        assert_eq!(e, [Edge { from: 0, to: 1 }]);
    }

    /// What every picture must be: arrows between boxes drawn, none to
    /// itself, none another way implies, none from a folded box; and each
    /// group drawn reached by one, unless too many keep it to draw them.
    fn well_formed(p: &Picture) {
        key_names_what_is_drawn(p);
        let n = p.nodes.len();
        let mut next: Vec<Vec<usize>> = vec![vec![]; n];
        for e in &p.edges {
            assert!(e.from < n && e.to < n && e.from != e.to, "{e:?}");
            assert!(!p.nodes[e.from].folded && !p.nodes[e.to].folded, "{e:?}");
            next[e.from].push(e.to);
        }
        for e in &p.edges {
            // Reached from e.from without e itself?
            let mut stack: Vec<usize> = next[e.from]
                .iter()
                .copied()
                .filter(|&x| x != e.to)
                .collect();
            let mut been = vec![false; n];
            while let Some(x) = stack.pop() {
                assert_ne!(x, e.to, "{e:?} is implied by another way");
                if !std::mem::replace(&mut been[x], true) {
                    stack.extend(&next[x]);
                }
            }
        }
    }

    /// The key has a row for every shape, colour and dashed border the
    /// picture draws, and none for what it doesn't.
    fn key_names_what_is_drawn(p: &Picture) {
        let shape = |k: Kind| match k {
            Kind::Running => Kind::Root,
            Kind::Garbage => Kind::Group,
            k => k,
        };
        let drawn: HashSet<_> = p.nodes.iter().map(|n| shape(n.kind)).collect();
        let keyed: HashSet<_> = p
            .legend
            .iter()
            .filter(|k| k.state == State::Plain && !k.folded && k.bytes == 0)
            .map(|k| k.kind)
            .collect();
        assert_eq!(drawn, keyed, "shapes: {:?}", p.legend);
        let drawn: HashSet<_> = p
            .nodes
            .iter()
            .map(|n| n.state)
            .filter(|&s| s != State::Plain)
            .collect();
        let keyed: HashSet<_> = p
            .legend
            .iter()
            .map(|k| k.state)
            .filter(|&s| s != State::Plain)
            .collect();
        assert_eq!(drawn, keyed, "colours: {:?}", p.legend);
        // A colour or the dashed border is shown on a shape that has it.
        for k in p
            .legend
            .iter()
            .filter(|k| k.state != State::Plain || k.folded)
        {
            assert!(
                p.nodes.iter().any(|n| n.kind == k.kind
                    && (k.state == State::Plain || n.state == k.state)
                    && (!k.folded || n.folded)),
                "{:?} is drawn on no such box",
                k.lines
            );
        }
        assert_eq!(
            p.nodes.iter().any(|n| n.folded),
            p.legend.iter().any(|k| k.folded),
            "dashed: {:?}",
            p.legend
        );
        let big = p.nodes.iter().any(|n| n.bytes >= SIZED);
        assert_eq!(
            big,
            p.legend.iter().any(|k| k.bytes > 0),
            "size: {:?}",
            p.legend
        );
        assert!(
            p.legend
                .iter()
                .all(|k| k.lines.len() == 1 && !k.lines[0].is_empty())
        );
    }

    /// Every box, drawn or folded, garbage too, holds the whole store
    /// once: the store's own total, not a sum the picture made.
    fn adds_up_to_the_store(l: &Loaded, p: &Picture) {
        let all: u64 = p.nodes.iter().map(|x| x.bytes).sum();
        assert_eq!(all, l.snapshot.nar_size.iter().sum::<u64>());
        let garbage: u64 = p
            .nodes
            .iter()
            .filter(|x| x.kind == Kind::Garbage)
            .map(|x| x.bytes)
            .sum();
        assert_eq!(garbage, l.analysis.garbage_bytes);
    }

    /// In `needs`, the path refers to every dependency: none floats, even
    /// one whose own path others need too (in a group, adding nothing).
    fn every_dependency_has_an_arrow_in(p: &Picture) {
        for (i, x) in p.nodes.iter().enumerate().skip(1) {
            if x.kind == Kind::Path && !x.folded {
                let arrow_in = p.edges.iter().any(|e| e.to == i);
                assert!(arrow_in, "{:?} has no arrow in", x.lines);
            }
        }
    }

    /// Every dependency is in the picture once: its own box, named in its
    /// group's, or counted in "N more dependencies".
    fn every_dependency_is_there(l: &Loaded, p: &Picture, w: &Within) {
        let own = p.nodes[1..]
            .iter()
            .filter(|x| x.kind == Kind::Path && !x.folded)
            .count();
        let named: usize = p.nodes.iter().map(|x| used_directly(x).len()).sum();
        let more: usize = p
            .nodes
            .iter()
            .filter(|x| x.kind == Kind::Path && x.folded)
            .map(|x| {
                x.lines[0]
                    .split(' ')
                    .next()
                    .unwrap()
                    .replace(',', "")
                    .parse::<usize>()
                    .unwrap()
            })
            .sum();
        assert_eq!(
            own + named + more,
            w.deps.len(),
            "{} deps: {own} drawn, {named} named, {more} counted",
            l.snapshot
                .display_name(w.deps.first().copied().unwrap_or(0))
        );
    }

    /// The lines after "uses directly:" in a group's label, as names.
    fn used_directly(x: &Node) -> Vec<String> {
        let text = x.lines.join(" ");
        match text.split_once(" uses directly: ") {
            None => vec![],
            Some((_, names)) => names.split(" + ").map(|n| n.trim().to_string()).collect(),
        }
    }

    fn group_bytes(p: &Picture) -> u64 {
        p.nodes
            .iter()
            .filter(|x| x.kind == Kind::Group)
            .map(|x| x.bytes)
            .sum()
    }

    #[test]
    fn the_stores_picture_adds_up_on_the_fixture() {
        let l = fixture::loaded();
        let sh = sharing(&l.snapshot, &l.analysis);
        assert!(!sh.groups.is_empty());
        for cut in [
            Cut::from_flags(None, None, false),
            Cut::from_flags(Some(1), None, false),
            Cut::from_flags(None, Some(u64::MAX), false),
            Cut::from_flags(None, None, true),
        ] {
            let p = together(&l, &sh, cut);
            well_formed(&p);
            // Drawn or folded, every group is there once.
            assert_eq!(group_bytes(&p), sh.shared_bytes, "{cut:?}");
            adds_up_to_the_store(&l, &p);
        }
        let all = together(&l, &sh, Cut::from_flags(None, None, true));
        assert!(all.nodes.iter().all(|x| !x.folded), "--all folds nothing");
        assert!(
            all.nodes.iter().any(|x| x.kind == Kind::Generations),
            "a profile's generations are one box"
        );
    }

    /// A root's box holds what `roots` says it frees alone: the same
    /// paths, worked out from the sharing map rather than gc's dominators.
    #[test]
    fn a_roots_box_is_what_it_frees_alone() {
        let mut checked = 0;
        for seed in 0..80 {
            let l = random_loaded(seed, 40, 8);
            let sh = sharing(&l.snapshot, &l.analysis);
            let p = together(&l, &sh, Cut::from_flags(None, None, true));
            for (h, holder) in l.analysis.holders.iter().enumerate() {
                if crate::sharing::is_running(&l.analysis, h) {
                    continue;
                }
                let who = crate::report::describe_holder(&l, h);
                let mut same = p
                    .nodes
                    .iter()
                    .filter(|x| x.kind == Kind::Root && x.lines[0] == who);
                if let (Some(node), None) = (same.next(), same.next()) {
                    assert_eq!(node.bytes, holder.frees_alone_bytes, "seed {seed}: {who}");
                    checked += 1;
                }
            }
        }
        assert!(checked > 100, "{checked} roots checked");
    }

    /// `--top 1` draws one group and folds the rest into one box that
    /// says how to get them.
    #[test]
    fn groups_past_the_cut_are_one_box() {
        let l = (0..)
            .map(|seed| random_loaded(seed, 60, 8))
            .find(|l| sharing(&l.snapshot, &l.analysis).groups.len() > 3)
            .unwrap();
        let sh = sharing(&l.snapshot, &l.analysis);
        let one = together(&l, &sh, Cut::from_flags(Some(1), None, false));
        let drawn = one
            .nodes
            .iter()
            .filter(|x| x.kind == Kind::Group && !x.folded)
            .count();
        let folded: Vec<&Node> = one
            .nodes
            .iter()
            .filter(|x| x.kind == Kind::Group && x.folded)
            .collect();
        assert_eq!((drawn, folded.len()), (1, 1));
        assert_eq!(folded[0].bytes, sh.shared_bytes - sh.groups[0].bytes);
        let more = format!("{} smaller groups", sh.groups.len() - 1);
        assert_eq!(folded[0].lines[0], more);
        assert!(
            one.notes.iter().any(|n| n.contains("--all")),
            "{:?}",
            one.notes
        );
        // By size: only what's at least that big.
        let big = together(
            &l,
            &sh,
            Cut::from_flags(None, Some(sh.groups[1].bytes), false),
        );
        let drawn = big
            .nodes
            .iter()
            .filter(|x| x.kind == Kind::Group && !x.folded)
            .count();
        let fits = sh
            .groups
            .iter()
            .filter(|g| g.bytes >= sh.groups[1].bytes)
            .count();
        assert_eq!(drawn, fits);
    }

    /// A dependency's box says what the needs page's "adds" does, and the
    /// groups, drawn or folded, are all its dependencies share.
    #[test]
    fn a_paths_picture_says_what_needs_says() {
        let l = fixture::loaded();
        let s = &l.snapshot;
        let mut ex = crate::explore::Explorer::new(s);
        let mut checked = 0;
        for path in 0..s.len() as u32 {
            let w = within(s, path);
            if w.sharing.groups.is_empty() {
                continue;
            }
            checked += 1;
            let p = needs(&l, path, &w, Cut::from_flags(None, None, true));
            well_formed(&p);
            every_dependency_has_an_arrow_in(&p);
            for cut in [
                Cut::from_flags(None, None, true),
                Cut::from_flags(Some(1), None, false),
                Cut::from_flags(None, Some(u64::MAX), false),
            ] {
                every_dependency_is_there(&l, &needs(&l, path, &w, cut), &w);
            }
            assert_eq!(group_bytes(&p), w.sharing.shared_bytes);
            assert_eq!(p.nodes[0].bytes, ex.closure(s, path).0);
            // A dependency that adds something has a box of its own, in
            // `within`'s order after the path, with what it adds; one that
            // adds nothing is named in the box of the group its path is in,
            // and in no other, and has no box of its own.
            let adds = ex.dependencies(s, path);
            let mut next = 1;
            for &d in &w.deps {
                let dep = adds.iter().find(|x| x.path == d).unwrap();
                let name = crate::report::called(&l, d);
                let naming: Vec<&Node> = p
                    .nodes
                    .iter()
                    .filter(|x| used_directly(x).contains(&name))
                    .collect();
                if dep.only_via_bytes == 0 {
                    assert_eq!(naming.len(), 1, "{name}: {:?}", p.nodes);
                    let g = w.sharing.group_of[d as usize];
                    assert_ne!(g, NONE, "{name} adds nothing, so others need it");
                    assert_eq!(naming[0].bytes, w.sharing.groups[g as usize].bytes);
                } else {
                    assert!(naming.is_empty(), "{name}");
                    assert_eq!(p.nodes[next].lines[0], s.display_name(d), "{d}");
                    assert_eq!(p.nodes[next].bytes, dep.only_via_bytes, "{d}");
                    next += 1;
                }
            }
            assert!(p.nodes[next..].iter().all(|x| x.kind != Kind::Path));
            // The path is itself, what each dependency adds, and the groups.
            let alone: u64 = w.alone.iter().map(|a| a.0).sum();
            let own = s.nar_size[path as usize];
            assert_eq!(own + alone + w.sharing.shared_bytes, p.nodes[0].bytes);
        }
        assert!(
            checked > 0,
            "no path in the fixture has dependencies that share"
        );
    }

    /// A shape only a folded box has ("108 more roots") is in the key too:
    /// dashed says it's folded, not what it is.
    #[test]
    fn a_folded_boxs_shape_is_in_the_key() {
        let folded = Node {
            kind: Kind::Root,
            state: State::Kept,
            folded: true,
            lines: vec!["9 more roots".into()],
            bytes: 0,
        };
        let key = legend(&[folded], Of::Together);
        assert!(
            key.iter()
                .any(|k| k.kind == Kind::Root && k.state == State::Plain && !k.folded),
            "{key:?}"
        );
        assert!(key.iter().any(|k| k.folded), "{key:?}");
    }

    /// A group of at most `NAMED` paths names every one, biggest first,
    /// and they are its paths: their sizes add up to its own. A bigger one
    /// names its biggest and counts the rest.
    #[test]
    fn a_small_group_names_every_path() {
        let (mut small, mut big) = (0, 0);
        for seed in 0..40 {
            let l = random_loaded(seed, 40, 8);
            let s = &l.snapshot;
            let sh = sharing(s, &l.analysis);
            let few = few_paths(&l, &sh);
            for (g, gr) in sh.groups.iter().enumerate() {
                let text = group_called(&l, gr, &few[g]).join(" ");
                if gr.paths <= NAMED {
                    small += 1;
                    assert_eq!(few[g].len(), gr.paths as usize);
                    let sum: u64 = few[g].iter().map(|&v| s.nar_size[v as usize]).sum();
                    assert_eq!(sum, gr.bytes);
                    assert!(
                        few[g]
                            .windows(2)
                            .all(|w| s.nar_size[w[0] as usize] >= s.nar_size[w[1] as usize])
                    );
                    for &v in &few[g] {
                        assert!(text.contains(&crate::report::called(&l, v)), "{text}");
                    }
                    assert!(!text.contains(" more"), "{text}");
                } else {
                    big += 1;
                    assert!(few[g].is_empty());
                    assert!(
                        text.ends_with(&format!("and {} more", count(gr.paths as u64 - 1))),
                        "{text}"
                    );
                }
            }
        }
        assert!(small > 0 && big > 0, "{small} small, {big} big");
    }

    #[test]
    fn pictures_of_random_stores_are_well_formed() {
        for seed in 0..60 {
            let l = random_loaded(seed, 40, 8);
            let sh = sharing(&l.snapshot, &l.analysis);
            for cut in [
                Cut::from_flags(Some(3), None, false),
                Cut::from_flags(None, None, true),
            ] {
                let p = together(&l, &sh, cut);
                well_formed(&p);
                assert_eq!(group_bytes(&p), sh.shared_bytes);
                // A group drawn has an arrow in, unless more roots keep it
                // than are drawn for one.
                let alone = p
                    .nodes
                    .iter()
                    .enumerate()
                    .filter(|(i, x)| {
                        x.kind == Kind::Group && !x.folded && !p.edges.iter().any(|e| e.to == *i)
                    })
                    .count();
                let shown = cut.keep(sh.groups.iter().map(|g| g.bytes));
                let crowded = (0..shown)
                    .filter(|&g| {
                        sh.holders(g).len() + usize::from(!sh.running(g).is_empty()) > MOST_FOR_ONE
                    })
                    .count();
                assert!(
                    alone <= crowded,
                    "seed {seed}: {alone} groups float, {crowded} crowded"
                );
                adds_up_to_the_store(&l, &p);
                for path in (0..l.snapshot.len() as u32).step_by(7) {
                    let w = within(&l.snapshot, path);
                    let q = needs(&l, path, &w, cut);
                    well_formed(&q);
                    every_dependency_has_an_arrow_in(&q);
                    every_dependency_is_there(&l, &q, &w);
                    let one = needs(&l, path, &w, Cut::from_flags(Some(1), None, false));
                    every_dependency_is_there(&l, &one, &w);
                    assert_eq!(group_bytes(&q), w.sharing.shared_bytes);
                }
            }
        }
    }
}
