//! What the map on a page shows, and what is inside the selection.

use trek_core::build;
use trek_core::format::plural;

use super::app::{App, Row, View};
use super::lists::{find_group, short};
use super::treemap;

/// What the map on a page shows.
pub struct PageMap {
    /// Which page (and which selection, when it follows the cursor).
    key: String,
    pub title: String,
    pub groups: Vec<treemap::Group>,
    /// The size of the whole this is only part of.
    pub of: Option<u64>,
    /// The selection: paths to bring out, the rest faded.
    set_key: Option<Row>,
    pub set: Option<Vec<bool>>,
    /// Or one path.
    pub path: Option<u32>,
    /// Or a package of several paths, by name, lit in `set`: named on the
    /// strip when none has a box of its own, as one path would be.
    pub parts: Option<(String, Vec<u32>)>,
    /// Or as a profile's generations, oldest first: how it grew.
    pub timeline: Option<Vec<Step>>,
}

/// One generation on the timeline: what it needs in all, and how much of
/// that wasn't in the one before.
pub struct Step {
    pub number: u32,
    pub total: u64,
    pub new: u64,
    pub here: bool,
}

/// What opening the selection would show, biggest first.
pub struct Peek {
    key: (u64, Row),
    pub title: String,
    pub paths: Vec<u32>,
}

impl App {
    pub fn store_map(&mut self) -> &[treemap::Group] {
        if let (None, Some(d)) = (&self.store_map, &self.data) {
            self.store_map = Some(treemap::whole_store(d));
        }
        self.store_map.as_deref().unwrap_or_default()
    }

    /// The map for the page on screen, if it has one: what the page is
    /// about, or everything the selection needs.
    pub fn page_map(&mut self) -> Option<&PageMap> {
        let d = self.data.clone()?;
        let view = self.level().view.clone();
        let row = self.selected_row().cloned();
        let (a, s) = (&d.analysis, &d.snapshot);
        let all = || 0..s.len() as u32;
        let sel = self.selected_path();
        let follows = matches!(view, View::Generations | View::Why(_) | View::Search(_));
        let mut key = format!("{} {view:?} {:?}", self.data_seq, sel.filter(|_| follows));
        let mut plan = Vec::new();
        if view == View::Next {
            // What `changing` is worked out from, not what it works out:
            // that walks the running system, every frame. The cost's
            // dependencies come later, and light up more.
            let deps = (self.update.cost()).map(|c| c.as_ref().map(|c| c.dependencies.len()).ok());
            key.push_str(&format!(" {:?} {deps:?}", self.update.shown_key()));
        }
        if view == View::Cleanup {
            key.push_str(&format!(" {:?}", self.ticked));
            plan = self.plan().map(|p| p.paths.clone()).unwrap_or_default();
        }
        if self.page_map.as_ref().is_none_or(|m| m.key != key) {
            let closure = |p: u32| {
                let mut list = Vec::new();
                trek_core::graph::Marks::new(s.len()).reach(&s.refs, &[p], |v| list.push(v));
                list
            };
            let name = |p: u32| short(Some(&d), s.base_name(p));
            let one = |title: String, paths: Vec<u32>| {
                (
                    title,
                    vec![treemap::group(&d, "", false, paths.into_iter())],
                )
            };
            let needs = |p: u32| one(format!("everything {} needs", name(p)), closure(p));
            let mask = |f: &dyn Fn(u8) -> bool| -> Vec<u32> {
                all().filter(|&p| f(a.mask[p as usize])).collect()
            };
            let mut of = None;
            let changing = match view {
                View::Next => super::update::changing(self),
                _ => vec![],
            };
            let (title, groups) = match &view {
                View::Home | View::Config => return None,
                View::Installed => {
                    let items = self.places.iter().flat_map(|p| &p.items);
                    let mut paths: Vec<u32> = items.flat_map(|i| i.paths.iter().copied()).collect();
                    paths.sort_unstable();
                    paths.dedup();
                    one("installed packages, without dependencies".into(), paths)
                }
                View::Space | View::AllRoots => (
                    format!(
                        "your Nix store  {}",
                        trek_core::format::bytes(a.total_bytes)
                    ),
                    self.store_map().to_vec(),
                ),
                // Not knowing what Nix keeps, nothing is known to go: no
                // cleanup, and no map of "everything".
                View::Cleanup if trek_core::cleanup::refusal(&d).is_some() => return None,
                View::Garbage if d.roots_error.is_some() => return None,
                View::Cleanup => one("everything that would go".into(), plan),
                View::Garbage => one("all the garbage".into(), mask(&|m| m == 0)),
                View::Shared => one("everything shared".into(), mask(&|m| m.count_ones() > 1)),
                View::Category(c) => one(
                    format!("kept only by {}", c.label()),
                    mask(&|m| m == c.bit()),
                ),
                View::Frees(b, _) => {
                    let t = s.lookup(b)?;
                    let paths: Vec<u32> = all().filter(|&p| a.owner[p as usize] == t).collect();
                    // Frees nothing: what it needs, kept by others too. "It",
                    // as the page names its root: another may be at the path.
                    match paths.is_empty() {
                        true => one("everything it needs".into(), closure(t)),
                        false => one("everything it would free".into(), paths),
                    }
                }
                View::Group(names, running) => {
                    let sh = self.sharing.as_ref()?;
                    let g = find_group(&d, sh, names, *running)?;
                    one("everything in this group".into(), sh.paths(s, g))
                }
                View::NeedsAll(b) => needs(s.lookup(b)?),
                View::Needs(b) => {
                    // Each at its own size: with deps they would overlap,
                    // and only-via leaves most of them out.
                    let p = s.lookup(b)?;
                    let direct: Vec<u32> =
                        s.refs.succ(p).iter().copied().filter(|&c| c != p).collect();
                    of = Some(closure(p).iter().map(|&c| s.nar_size[c as usize]).sum());
                    let n = direct.len() as u64;
                    one(plural(n, "direct need", "direct needs"), direct)
                }
                View::Build(b, deep) => {
                    // What the recipes made that is here: the compilers
                    // and libraries, rather than the tiny recipes.
                    let drv = build::recipe(s, s.lookup(b)?)?;
                    let mut uses = vec![false; s.len()];
                    let inputs = if *deep {
                        closure(drv)
                    } else {
                        s.refs.succ(drv).to_vec()
                    };
                    for p in inputs {
                        uses[p as usize] = p != drv;
                    }
                    let mut here: Vec<u32> = s
                        .drv_outputs
                        .iter()
                        .filter(|&&(r, _)| uses[r as usize])
                        .map(|&(_, o)| o)
                        .chain(all().filter(|&p| uses[p as usize] && !build::is_recipe(s, p)))
                        .collect();
                    here.sort_unstable();
                    here.dedup();
                    let what = if *deep {
                        "already here, of everything the build uses"
                    } else {
                        "already here, of what the build uses directly"
                    };
                    one(what.into(), here)
                }
                View::Next if !changing.is_empty() => {
                    one("what it would replace, as it is now".into(), changing)
                }
                View::Compare(..) | View::Diff(..) => {
                    let (o, n) = self.compared_paths(&view)?;
                    let old = closure(o);
                    let mut paths = closure(n);
                    let old: std::collections::HashSet<u32> = old.into_iter().collect();
                    paths.retain(|p| !old.contains(p));
                    let title = match self.pair(&view) {
                        Some(pair) => format!("new in generation {}", pair.new.number),
                        None => format!("new in {}", name(n)),
                    };
                    match paths.is_empty() {
                        true => ("your Nix store".into(), self.store_map().to_vec()),
                        false => one(title, paths),
                    }
                }
                View::Next => ("your Nix store".into(), self.store_map().to_vec()),
                View::Search(_) | View::Generations if sel.is_none() => {
                    ("your Nix store".into(), self.store_map().to_vec())
                }
                View::Generations | View::Why(_) | View::Search(_) => needs(sel?),
            };
            // On the generations page, the selected generation's profile
            // over time: each one's size, and what was new in it.
            let timeline = match (&view, &row) {
                (View::Generations, Some(Row::Gen(g))) => self.history.get(g.profile).map(|p| {
                    let mut prev: std::collections::HashSet<u32> = Default::default();
                    let mut steps = Vec::new();
                    for each in p.generations.iter().rev() {
                        let t = a.holders[each.holder].target;
                        let now: std::collections::HashSet<u32> = closure(t).into_iter().collect();
                        let size = |p: &u32| s.nar_size[*p as usize];
                        steps.push(Step {
                            number: each.number,
                            total: now.iter().map(size).sum(),
                            new: now.difference(&prev).map(size).sum(),
                            here: each.holder == g.holder,
                        });
                        prev = now;
                    }
                    steps
                }),
                _ => None,
            };
            let (title, of) = match &timeline {
                Some(_) => ("how it grew, generation by generation".to_string(), None),
                None => (title, of),
            };
            self.page_map = Some(PageMap {
                key,
                of,
                title,
                groups,
                set_key: None,
                set: None,
                path: None,
                parts: None,
                timeline,
            });
        }
        // What the cursor is on: worked out when it moves, not each frame,
        // as some of it walks the whole store.
        if self.page_map.as_ref().is_some_and(|m| m.set_key != row) {
            // A package in several paths (its manual, its libraries): all of
            // them light up, not the one the row goes to.
            let parts: Option<Vec<u32>> = match &row {
                Some(Row::Package(r)) => self
                    .places
                    .get(r.place)
                    .and_then(|p| p.items.get(r.index))
                    .map(|i| i.paths.clone())
                    .filter(|paths| paths.len() > 1),
                // A package that changed: all its paths. One of the system's,
                // with what only it needs (chromium-unwrapped with chromium);
                // else every path by its name.
                Some(Row::Change(i, _)) => self.change(*i).map(|c| {
                    let pair = self.pair(&view);
                    let at = pair.map(|p| match c.new {
                        Some(_) => p.target(&d, p.new),
                        None => p.target(&d, p.old),
                    });
                    if view == View::Next {
                        return super::update::now_paths(self, |n| n == c.name);
                    }
                    match at.filter(|_| !c.dependency) {
                        Some(t) => trek_core::history::parts(s, t, &c.name),
                        None => {
                            let of = |p: &u32| {
                                trek_core::history::package(s.display_name(*p)).0 == c.name
                            };
                            (0..s.len() as u32).filter(of).collect()
                        }
                    }
                }),
                _ => None,
            };
            // Rows that stand for packages by name: "and 34 packages rebuilt
            // at the same version", "▸ 38 more it needs", and what they list.
            // Between generations, their paths that came (or went); in an
            // update, the ones running now.
            type Names = std::collections::BTreeSet<String>;
            let one = |n: &str| -> Names { [n.to_string()].into() };
            let named: Option<(Names, Vec<u32>)> = match &row {
                Some(Row::Rebuilt(_)) => {
                    let names: Names = match view {
                        View::Next => {
                            let c = self.update.cost().and_then(|c| c.as_ref().ok());
                            let whole = c.and_then(|c| c.whole.as_ref());
                            match whole {
                                Some(w) => Some(w.rebuilt_names.iter().cloned().collect()),
                                None => c.map(|c| c.rebuilt_names.iter().cloned().collect()),
                            }
                        }
                        _ => self
                            .compared_for(&view)
                            .map(|c| c.preview.rebuilt_names.iter().cloned().collect()),
                    }
                    .unwrap_or_default();
                    Some((names, vec![]))
                }
                Some(Row::RebuiltOne(n)) => Some((one(n), vec![])),
                Some(Row::Brings(i)) => self.change(*i).map(|c| {
                    let names = c.brought.iter().map(|b| b.name.clone()).collect();
                    let paths = c
                        .brought
                        .iter()
                        .filter_map(|b| s.lookup(b.path.as_deref()?));
                    (names, paths.collect())
                }),
                Some(Row::Elsewhere) => self.shown_preview().map(|p| {
                    let all = &p.more;
                    let names = all.iter().map(|b| b.name.clone()).collect();
                    let paths = all.iter().filter_map(|b| s.lookup(b.path.as_deref()?));
                    (names, paths.collect())
                }),
                Some(Row::ElsewhereOne(j)) => self.elsewhere(*j).map(|b| {
                    let path = b.path.as_deref().and_then(|p| s.lookup(p));
                    (one(&b.name), path.into_iter().collect())
                }),
                Some(Row::Brought(i, j)) => {
                    self.change(*i).and_then(|c| c.brought.get(*j)).map(|b| {
                        let path = b.path.as_deref().and_then(|p| s.lookup(p));
                        (one(&b.name), path.into_iter().collect())
                    })
                }
                _ => None,
            };
            let rebuilt: Option<Vec<u32>> = named.and_then(|(names, mut paths)| match view {
                View::Next => Some(super::update::now_paths(self, |n| names.contains(n))),
                View::Compare(..) | View::Diff(..) => self.compared_paths(&view).map(|(o, n)| {
                    let mut marks = trek_core::graph::Marks::new(s.len());
                    let mut seen = vec![0u8; s.len()];
                    marks.reach(&s.refs, &[o], |v| seen[v as usize] |= 1);
                    marks.reach(&s.refs, &[n], |v| seen[v as usize] |= 2);
                    for (p, &b) in seen.iter().enumerate() {
                        let named = || {
                            names.contains(&trek_core::history::package(s.display_name(p as u32)).0)
                        };
                        if (b == 1 || b == 2) && named() {
                            paths.push(p as u32);
                        }
                    }
                    paths.sort_unstable();
                    paths.dedup();
                    paths
                }),
                _ => None,
            });
            let called = match &row {
                Some(Row::Package(r)) => self
                    .places
                    .get(r.place)
                    .and_then(|p| p.items.get(r.index))
                    .map(|i| format!("{} {}", i.name, i.version).trim_end().to_string()),
                Some(Row::Change(i, _)) => self.change(*i).map(|c| c.name.clone()),
                _ => None,
            };
            // Everything a root keeps, shared or not.
            let keeps = |t: u32| -> Vec<bool> {
                let mut v = vec![false; s.len()];
                trek_core::graph::Marks::new(s.len()).reach(&a.gc, &[t], |p| v[p as usize] = true);
                v
            };
            let set = match (&view, &row) {
                // A package of one path fades the rest too, as one of
                // several does, its box drawn or among the small ones.
                (View::Installed, Some(Row::Package(_))) if parts.is_none() => {
                    sel.map(|p| lit(s.len(), &[p]))
                }
                (
                    _,
                    Some(
                        Row::Rebuilt(_)
                        | Row::RebuiltOne(_)
                        | Row::Brings(_)
                        | Row::Brought(..)
                        | Row::Elsewhere
                        | Row::ElsewhereOne(_),
                    ),
                ) => rebuilt.map(|paths| lit(s.len(), &paths)),
                (_, Some(Row::Package(_) | Row::Change(..))) => {
                    parts.as_deref().map(|paths| lit(s.len(), paths))
                }
                (View::Space, Some(Row::Bucket(b))) => {
                    Some(a.mask.iter().map(|&m| b.holds(m)).collect())
                }
                (
                    View::AllRoots | View::Category(_),
                    Some(Row::Holder(h) | Row::ByKind(crate::tui::app::KindRow { holder: h, .. })),
                ) => Some(keeps(a.holders[*h].target)),
                // Everything running programs keep, shared or not.
                (View::AllRoots, Some(Row::Link(super::app::Link::InUse))) => {
                    let bit = trek_core::roots::Category::RunningPrograms.bit();
                    Some(a.mask.iter().map(|&m| m & bit != 0).collect())
                }
                (View::AllRoots, Some(Row::Group(g))) => self
                    .sharing
                    .as_ref()
                    .map(|sh| sh.group_of.iter().map(|x| x == g).collect()),
                _ => None,
            };
            let m = self.page_map.as_mut()?;
            m.parts = called.zip(parts);
            m.set = set;
            m.set_key = row;
        }
        let m = self.page_map.as_mut()?;
        m.path = match (&view, sel) {
            _ if follows || m.parts.is_some() => None,
            (View::Space | View::AllRoots | View::Category(_) | View::Cleanup, _) => None,
            // A recipe stands for what it made.
            (View::Build(..), Some(p)) if build::is_recipe(s, p) => s
                .drv_outputs
                .iter()
                .filter(|&&(r, _)| r == p)
                .map(|&(_, o)| o)
                .max_by_key(|&o| s.nar_size[o as usize]),
            (_, sel) => sel,
        };
        self.page_map
            .as_ref()
            .filter(|m| m.groups.iter().any(|g| g.bytes > 0))
    }

    /// Whether there is anything inside the selection to show.
    pub fn can_peek(&self) -> bool {
        self.selected_path().is_some()
            || matches!(self.selected_row(), Some(Row::Bucket(_) | Row::Group(_)))
    }

    /// What is inside the selection, or what it needs.
    pub fn peek(&mut self) -> Option<&Peek> {
        let d = self.data.clone()?;
        let row = self.selected_row()?.clone();
        let key = (self.data_seq, row);
        if self.peek.as_ref().is_none_or(|p| p.key != key) {
            let (a, s) = (&d.analysis, &d.snapshot);
            let (title, mut paths) = match &key.1 {
                Row::Bucket(b) => {
                    let all = 0..s.len() as u32;
                    (
                        "the biggest paths here".to_string(),
                        all.filter(|&p| b.holds(a.mask[p as usize])).collect(),
                    )
                }
                Row::Group(g) => (
                    "the biggest paths here".to_string(),
                    self.sharing.as_ref()?.biggest(s, *g as usize, SHOWN),
                ),
                _ => {
                    let p = self.selected_path()?;
                    let mut v = Vec::new();
                    trek_core::graph::Marks::new(s.len()).reach(&s.refs, &[p], |q| {
                        if q != p {
                            v.push(q);
                        }
                    });
                    let name = short(Some(&d), s.base_name(p));
                    (format!("the biggest paths {name} needs"), v)
                }
            };
            paths.sort_unstable_by_key(|&p| (std::cmp::Reverse(s.nar_size[p as usize]), p));
            paths.truncate(SHOWN);
            self.peek = Some(Peek { key, title, paths });
        }
        self.peek.as_ref()
    }
}

/// How many paths opening the selection shows.
const SHOWN: usize = 200;

/// `n` paths, only `paths` among them lit.
fn lit(n: usize, paths: &[u32]) -> Vec<bool> {
    let mut v = vec![false; n];
    for &p in paths {
        v[p as usize] = true;
    }
    v
}

#[cfg(test)]
mod tests {
    use super::super::app::Tab;
    use super::super::theme::Theme;
    use super::*;

    #[test]
    fn the_map_lights_what_the_cursor_is_on_as_it_moves() {
        let mut a = App::new_with(trek_core::fixture::loaded(), Theme::new(true, true));
        a.rebuild_rows();
        a.switch_tab(Tab::Installed);
        let packages: Vec<usize> = (a.level().rows.iter().enumerate())
            .filter(|(_, r)| matches!(r, Row::Package(_)))
            .map(|(i, _)| i)
            .collect();
        assert!(packages.len() >= 2, "{packages:?}");
        // Down the list and back up: each time, what is lit is the row's.
        for &i in packages.iter().chain(packages.iter().rev()) {
            a.move_to(i);
            let sel = a.selected_path().unwrap();
            for _ in 0..2 {
                let set = a.page_map().and_then(|m| m.set.clone()).unwrap();
                let on: Vec<u32> = (0..set.len() as u32).filter(|&p| set[p as usize]).collect();
                assert!(on.contains(&sel), "row {i}: {on:?} without {sel}");
            }
        }
    }
}
