//! What each page lists.

use trek_core::build;
use trek_core::explore::Explorer;
use trek_core::format::{count, plural};
use trek_core::history::Profile;
use trek_core::installed::Kind;
use trek_core::load::Loaded;
use trek_core::roots::Category;
use trek_core::sharing::Sharing;

use super::app::{Asked, Bucket, Facts, GenRow, Link, PkgRow, ROW_LIMIT, Row, View};
use super::find;
use super::narrow::Narrow;

pub(super) fn gen_rows(history: &[Profile], profile: usize) -> impl Iterator<Item = Row> + '_ {
    let gens = history[profile].generations.iter().enumerate();
    gens.map(move |(index, g)| {
        Row::Gen(GenRow {
            profile,
            index,
            holder: g.holder,
        })
    })
}

/// Where Enter on a path goes: down to what it needs. For a recipe that is
/// what the build uses.
pub(super) fn down(d: &Loaded, p: u32) -> View {
    let base = d.snapshot.base_name(p).to_string();
    if build::is_recipe(&d.snapshot, p) {
        View::Build(base, false)
    } else {
        View::Needs(base)
    }
}

/// A readable name for a path: the root's description when a root points
/// at it ("system, generation 3"), else its name without the hash.
pub(super) fn subject(d: &Loaded, base: &str) -> String {
    let Some(id) = d.snapshot.lookup(base) else {
        return base.to_string();
    };
    if let Some(i) = trek_core::report::root_at(d, id) {
        return trek_core::report::describe_holder(d, i);
    }
    d.snapshot.display_name(id).to_string()
}

/// The two ends of a why page from a path (`W`), as its title names them:
/// a root by whose it is, a path by its name; two of one name with the
/// start of their hash, as the compare page has them.
pub(super) fn from_and_to(d: &Loaded, from: &str, to: &str) -> (String, String) {
    let s = &d.snapshot;
    let (Some(a), Some(b)) = (s.lookup(from), s.lookup(to)) else {
        return (from.to_string(), to.to_string());
    };
    let hashes = s.twin_hashes_among(&[a, b]);
    // As every face calls the start ("system 7"); a path, with its hash
    // when the other has its name.
    let start = match hashes[0] {
        Some(h) => trek_core::store::twin_label(s.display_name(a), Some(h)),
        None => trek_core::report::start_called(d, a),
    };
    (
        start,
        trek_core::store::twin_label(s.display_name(b), hashes[1]),
    )
}

/// The root of `kind` at path `t`: a frees page's, as two roots of two
/// kinds can point at one path.
pub(super) fn root_of_kind(d: &Loaded, t: u32, kind: Category) -> Option<usize> {
    let a = &d.analysis;
    a.holders_at(t).find(|&h| a.holders[h].category == kind)
}

/// What a frees page is about: its root, described.
pub(super) fn frees_subject(d: &Loaded, base: &str, kind: Category) -> String {
    match d
        .snapshot
        .lookup(base)
        .and_then(|t| root_of_kind(d, t, kind))
    {
        Some(h) => trek_core::report::describe_holder(d, h),
        None => subject(d, base),
    }
}

pub(super) fn short(d: Option<&Loaded>, base: &str) -> String {
    let name = d
        .map(|d| subject(d, base))
        .unwrap_or_else(|| base.to_string());
    trek_core::format::brief(&name, 36)
}

/// The view that opens sharing group `g`.
pub(super) fn group_view(d: &Loaded, sh: &Sharing, g: usize) -> View {
    let names = sh
        .holders(g)
        .iter()
        .map(|h| {
            d.snapshot
                .base_name(d.analysis.holders[h].target)
                .to_string()
        })
        .collect::<std::collections::BTreeSet<String>>()
        .into_iter()
        .collect();
    View::Group(names, !sh.running(g).is_empty())
}

/// The sharing group a `View::Group` names, if it still exists.
pub(super) fn find_group(
    d: &Loaded,
    sh: &Sharing,
    names: &[String],
    running: bool,
) -> Option<usize> {
    let mut hs = Vec::with_capacity(names.len());
    for b in names {
        let t = d.snapshot.lookup(b)?;
        let at = group_roots_at(d, t);
        if at.is_empty() {
            return None;
        }
        hs.extend(at);
    }
    hs.sort_unstable();
    hs.dedup();
    sh.find(&hs, running)
}

/// The roots at path `t` a sharing group lists (running programs aside):
/// a group names a path once even when two roots point at it (a generation
/// and a ./result), and those two are in every group together, keeping
/// the same.
fn group_roots_at(d: &Loaded, t: u32) -> Vec<usize> {
    let a = &d.analysis;
    (0..a.holders.len())
        .filter(|&h| a.holders[h].target == t && !trek_core::sharing::is_running(a, h))
        .collect()
}

/// Who keeps the group a `View::Group` names, from the names alone, an
/// item each: "system 1–6", "running programs".
pub(super) fn find_group_label(d: &Loaded, names: &[String], running: bool) -> Vec<String> {
    let mut hs: Vec<usize> = names
        .iter()
        .filter_map(|b| d.snapshot.lookup(b))
        .flat_map(|t| group_roots_at(d, t))
        .collect();
    hs.sort_unstable();
    hs.dedup();
    let mut s = trek_core::report::describe_set_parts(d, &hs);
    if running {
        s.push("running programs".into());
    }
    s
}

/// Sharing groups the every-root page lists before saying "and N more".
pub(super) const GROUPS_SHOWN: usize = 200;

/// The limit that asks for every row: a filter looks among all of them.
const ALL: usize = usize::MAX;

/// A page's rows, and how many there are when that isn't all of them.
pub(super) type Listing = (Vec<Row>, Option<usize>);

/// What a why page says of a garbage path: its `●` is drawn red.
pub(super) const GARBAGE: &str = "● garbage: nothing keeps it; a cleanup would delete it";

/// No more rows than a list can hold.
fn cap(mut rows: Vec<Row>, limit: usize) -> Listing {
    let total = rows.len();
    rows.truncate(limit);
    (rows, (total > limit).then_some(total))
}

/// A page with only something to say.
fn empty(msg: &str) -> Listing {
    (vec![Row::Note(msg.to_string())], None)
}

const GONE: &str = "this path is no longer in the store";

pub(super) fn rows_for(
    d: &Loaded,
    ex: &mut Option<Explorer>,
    sh: Option<&Sharing>,
    facts: Facts,
    view: &View,
    n: &Narrow,
) -> Listing {
    // Installed comes by name and opens biggest first: always sorted.
    if !n.active() && !matches!(view, View::Installed) {
        return all_rows(d, ex, sh, &facts, view, (ROW_LIMIT, true), n);
    }
    // All of them: what is looked for may be among the ones left out. Only
    // a filter looks among the folded ones; sorting leaves them folded.
    let fold = n.filter.trim().is_empty();
    let (rows, truncated) = all_rows(d, ex, sh, &facts, view, (ALL, fold), n);
    let rows = super::narrow::narrow(rows, d, sh, &facts, view, n);
    (rows, truncated)
}

fn all_rows(
    d: &Loaded,
    ex: &mut Option<Explorer>,
    sh: Option<&Sharing>,
    facts: &Facts,
    view: &View,
    (limit, fold): (usize, bool),
    n: &Narrow,
) -> Listing {
    let every_route = n.all;
    match view {
        View::Home => home(facts),
        View::Installed => installed_rows(d, facts),
        View::Generations => generations(d, facts),
        View::Next => (
            super::update::rows(
                facts.update,
                facts.places,
                &other_inputs(facts),
                facts.folds,
            ),
            None,
        ),
        View::Compare(..) | View::Diff(..) => (super::compare::rows(facts, view), None),
        View::Space => space(d),
        View::Config => {
            let rows = super::config::rows(facts.yours, facts.no_config, facts.next, fold);
            (rows, None)
        }
        View::AllRoots => all_roots(d, sh, limit, fold),
        View::Group(names, running) => group(d, sh, names, *running, limit),
        View::Category(c) => category(d, *c, limit),
        View::Shared => shared(d, limit),
        View::Cleanup => (super::cleanup::rows(d, facts), None),
        View::Garbage => garbage(d, limit),
        View::Frees(base, kind) => frees(d, base, *kind, limit),
        View::Why(base) => match &n.from {
            Some(from) => why_from(d, ex, facts, from, base, every_route),
            None => why(d, ex, facts, base, every_route),
        },
        View::Needs(base) => needs(d, ex, base, limit),
        View::Build(base, all) => building(d, ex, base, *all),
        View::NeedsAll(base) => needs_all(d, ex, base),
        View::Search(q) => find::rows(d, &facts.find, q, every_route),
    }
}

/// The flake inputs an update of nixpkgs leaves alone.
fn other_inputs(facts: &Facts) -> Vec<String> {
    let inputs = facts.yours.flake.iter().flat_map(|f| &f.inputs);
    let have = facts.update.check.as_ref().and_then(|c| c.as_ref().ok());
    let moves = have.and_then(|c| c.have.input.as_ref()).map(|i| &i.name);
    inputs
        .map(|i| &i.name)
        .filter(|n| Some(*n) != moves)
        .cloned()
        .collect()
}

fn home(facts: &Facts) -> Listing {
    let Facts { insights, .. } = *facts;
    // Only what status says can be selected: it's what you act on. The
    // generations and what's installed are there to look at; their pages
    // (3, 2) are for working with them.
    let rows: Vec<Row> = (0..insights.len()).map(Row::Insight).collect();
    (rows, None)
}

/// Your own profile, when `~/.nix-profile` points nowhere: said, or
/// only root's would show with no word about yours.
fn no_profile(d: &Loaded, rows: &mut Vec<Row>) {
    use trek_core::installed::NoProfile;
    if let Some(n) = trek_core::installed::no_profile(d) {
        if !rows.is_empty() {
            rows.push(Row::Note(String::new()));
        }
        rows.push(Row::divider(NoProfile::TITLE, NoProfile::NOTE));
        // Selectable: the inspector says all of it.
        rows.push(Row::Said(n.why()));
    }
}

fn installed_rows(d: &Loaded, facts: &Facts) -> Listing {
    let mut rows = Vec::new();
    // Whatever the groups are: what was known can be out of date.
    // Selectable, so the inspector shows all of it.
    if let Asked::Failed(e) = facts.asked {
        rows.push(Row::Said(format!("couldn't read your config: {e}")));
        rows.push(Row::Link(Link::ReadConfig));
    } else if let Some(e) = facts.no_switches {
        rows.push(Row::Said(format!(
            "couldn't tell which of your settings brought packages, so those count as NixOS's: {e}"
        )));
    } else if facts.ask {
        rows.push(Row::Link(Link::ReadConfig));
    } else if !facts.no_config.is_empty() {
        let lead = "so it can't say who asked for what. Say where yours is:";
        rows.extend(super::config::no_config_rows(facts.no_config, lead));
    } else if *facts.asked == Asked::Reading && facts.places.iter().all(|p| p.kind != Kind::System)
    {
        // Read again: the heading that says so otherwise isn't there.
        rows.push(Row::Note("reading your config…".into()));
    }
    if !rows.is_empty() && !facts.places.is_empty() {
        rows.push(Row::Note(String::new()));
    }
    for (place, p) in facts.places.iter().enumerate() {
        if place > 0 {
            rows.push(Row::Note(String::new()));
        }
        rows.push(Row::Place(place));
        rows.extend(p.items.iter().enumerate().map(|(index, i)| {
            Row::Package(PkgRow {
                place,
                index,
                path: i.path,
            })
        }));
    }
    no_profile(d, &mut rows);
    if rows.is_empty() {
        empty("no profile and no system: nothing is installed")
    } else {
        (rows, None)
    }
}

fn generations(d: &Loaded, facts: &Facts) -> Listing {
    let history = facts.history;
    let mut rows = Vec::new();
    for (i, p) in history.iter().enumerate() {
        if !rows.is_empty() {
            rows.push(Row::Note(String::new()));
        }
        // Numbers gone from its run first: never dropped for room, and
        // never a row each, however many.
        let deleted = trek_core::history::deleted_words(&p.deleted());
        let together = super::cleanup::together(facts, i);
        let note: Vec<String> = deleted.into_iter().chain([together]).collect();
        rows.push(Row::divider(&p.name, &note.join(" · ")));
        if let Some((other, both)) = facts.groups.with.get(i).cloned().flatten() {
            let both = trek_core::format::bytes(both);
            rows.push(Row::Note(format!(
                "with {other}'s old ones too: {both} together"
            )));
        }
        if facts.next && p.path == "/nix/var/nix/profiles/system" {
            rows.push(Row::Link(Link::Next));
        }
        rows.extend(gen_rows(history, i));
    }
    no_profile(d, &mut rows);
    if rows.is_empty() {
        empty("no generations found")
    } else {
        (rows, None)
    }
}

/// The space page's second question, after where the space is.
pub(super) const WHO_KEEPS: &str = "WHO KEEPS IT";

fn space(d: &Loaded) -> Listing {
    let a = &d.analysis;
    let mut cats = a.categories.clone();
    cats.sort_by_key(|c| std::cmp::Reverse(c.only_bytes));
    let mut rows = vec![Row::Section("kept by one kind of root".into())];
    rows.extend(cats.iter().map(|c| Row::Bucket(Bucket::Only(c.category))));
    rows.push(Row::Bucket(Bucket::Shared));
    rows.push(Row::Bucket(Bucket::Garbage));
    // The thing to do about it: a button, under the numbers that call for
    // it. Then the places that say who keeps the rest.
    rows.push(Row::Note(String::new()));
    rows.push(Row::Link(Link::Cleanup));
    rows.push(Row::Note(String::new()));
    rows.push(Row::Section(WHO_KEEPS.into()));
    rows.push(Row::Link(Link::Roots));
    rows.push(Row::Link(Link::Sharing));
    (rows, None)
}

/// Every root, with what running programs use folded into one line
/// (`fold`) when there are many.
fn all_roots(d: &Loaded, sh: Option<&Sharing>, limit: usize, fold: bool) -> Listing {
    let a = &d.analysis;
    let mut rows = Vec::new();
    // Hundreds of them, freeing nothing: a page of their own.
    const FEW: usize = 8;
    let all = 0..a.holders.len();
    let running = |&h: &usize| a.holders[h].category == Category::RunningPrograms;
    let fold = fold && all.clone().filter(running).count() > FEW;
    // Folded, naming them is on their own page, not here.
    if !fold && d.hidden_roots() > 0 && d.can_name_programs() {
        rows.push(Row::Link(Link::ShowPrograms));
    }
    // Before the list is cut short, or they'd push others off its end.
    let holders = all.filter(|h| !(fold && running(h))).map(Row::Holder);
    let (holders, truncated) = cap(holders.collect(), limit);
    rows.extend(holders);
    if fold {
        rows.push(Row::Link(Link::InUse));
    }
    // The roots that hold nothing in the store: said, as the CLI does,
    // not left out of the count.
    let nowhere = trek_core::report::unresolved_said(d);
    if !nowhere.is_empty() {
        rows.push(Row::Note(String::new()));
        rows.extend(nowhere.into_iter().map(Row::Note));
    }
    rows.push(Row::Note(String::new()));
    rows.push(Row::SharingHeading);
    match sh {
        None => rows.push(Row::Note("working out who shares what…".into())),
        Some(sh) if sh.groups.is_empty() => rows.push(Row::Note(
            "no store path is kept by more than one root".into(),
        )),
        Some(sh) => {
            // Under a filter, all of them, as with the roots above.
            let shown = if limit == ALL {
                sh.groups.len()
            } else {
                GROUPS_SHOWN.min(sh.groups.len())
            };
            rows.extend((0..shown as u32).map(Row::Group));
            if sh.groups.len() > shown {
                rows.push(Row::Note(format!(
                    "… and {} smaller groups (nix-trek together lists them all)",
                    count((sh.groups.len() - shown) as u64)
                )));
            }
        }
    }
    (rows, truncated)
}

fn group(
    d: &Loaded,
    sh: Option<&Sharing>,
    names: &[String],
    running: bool,
    limit: usize,
) -> Listing {
    let s = &d.snapshot;
    let Some(sh) = sh else {
        return empty("working out who shares what…");
    };
    let Some(g) = find_group(d, sh, names, running) else {
        return empty("this group is gone: which roots share what has changed");
    };
    let hs = sh.holders(g).to_vec();
    let run = sh.running(g).to_vec();
    let mut rows = Vec::new();
    rows.push(Row::Section(trek_core::report::group_heading(
        hs.len(),
        run.len(),
    )));
    rows.extend(hs.iter().map(|&h| Row::Holder(h)));
    if !run.is_empty() {
        rows.push(Row::Note(String::new()));
        rows.push(Row::Section(format!(
            "{} in use by running programs",
            plural(run.len() as u64, "path", "paths")
        )));
        rows.extend(run.iter().map(|&h| Row::Holder(h)));
    }
    // Only the rows shown are sorted: a group can hold thousands.
    let total = sh.groups[g].paths as usize;
    rows.push(Row::Note(String::new()));
    rows.push(Row::Section(format!(
        "its {}, biggest first",
        plural(total as u64, "path", "paths")
    )));
    rows.extend(sh.biggest(s, g, limit).into_iter().map(Row::Path));
    (rows, (total > limit).then_some(total))
}

fn category(d: &Loaded, c: Category, limit: usize) -> Listing {
    let a = &d.analysis;
    let all: Vec<usize> = (0..a.holders.len())
        .filter(|&i| a.holders[i].is(c))
        .collect();
    if all.is_empty() {
        return empty("no roots of this kind");
    }
    if c != Category::RunningPrograms {
        return cap(all.into_iter().map(Row::Holder).collect(), limit);
    }
    // One at a time most free nothing: what they share, they free together.
    let mut rows = Vec::new();
    if d.hidden_roots() > 0 && d.can_name_programs() {
        rows.push(Row::Link(Link::ShowPrograms));
    }
    if let Some(st) = a.categories.iter().find(|st| st.category == c) {
        rows.push(Row::Section(trek_core::report::running_together(
            st.only_bytes,
        )));
    }
    let total = all.len();
    // Each list is cut short on its own; what's left out is of them all.
    let mut cut = false;
    for (title, list) in trek_core::report::running_split(d, &all) {
        rows.push(Row::Note(String::new()));
        rows.push(Row::Section(title));
        let (r, t) = cap(list.into_iter().map(Row::Holder).collect(), limit);
        cut |= t.is_some();
        rows.extend(r);
    }
    (rows, cut.then_some(total))
}

fn shared(d: &Loaded, limit: usize) -> Listing {
    let a = &d.analysis;
    if a.biggest_shared.is_empty() {
        return empty("nothing is shared between kinds of root");
    }
    let total = a.shared_paths as usize;
    biggest(d, Bucket::Shared, &a.biggest_shared, total, limit)
}

fn garbage(d: &Loaded, limit: usize) -> Listing {
    let a = &d.analysis;
    if a.biggest_garbage.is_empty() {
        return empty("no garbage: a cleanup would free nothing");
    }
    let total = a.garbage_paths as usize;
    biggest(d, Bucket::Garbage, &a.biggest_garbage, total, limit)
}

/// The paths in a bucket: the biggest, which are at hand, or all of them.
fn biggest(d: &Loaded, b: Bucket, some: &[u32], total: usize, limit: usize) -> Listing {
    let s = &d.snapshot;
    if total <= some.len() || limit <= some.len() {
        let rows = some.iter().map(|&p| Row::Path(p)).collect();
        return (rows, (total > some.len()).then_some(total));
    }
    let all = 0..s.len() as u32;
    let mut all: Vec<u32> = all
        .filter(|&p| b.holds(d.analysis.mask[p as usize]))
        .collect();
    all.sort_by_key(|&p| (std::cmp::Reverse(s.nar_size[p as usize]), p));
    cap(all.into_iter().map(Row::Path).collect(), limit)
}

fn frees(d: &Loaded, base: &str, kind: Category, limit: usize) -> Listing {
    let a = &d.analysis;
    let s = &d.snapshot;
    let Some(t) = s.lookup(base) else {
        return empty(GONE);
    };
    let mut owned: Vec<u32> = (0..s.len() as u32)
        .filter(|&v| a.owner[v as usize] == t)
        .collect();
    if !owned.is_empty() {
        owned.sort_by_key(|&v| std::cmp::Reverse(s.nar_size[v as usize]));
        return cap(owned.into_iter().map(Row::Path).collect(), limit);
    }
    // Say who else keeps it, and what it needs: kept by them too.
    let me = root_of_kind(d, t, kind);
    let why = trek_core::report::frees_nothing(d, me);
    // Other roots at this very path, each a root of its own: its diamond,
    // and Enter goes to it.
    let notes: Vec<Row> = match me {
        Some(me) => (0..a.holders.len())
            .filter(|&h| a.holders[h].target == t && h != me)
            .map(|holder| {
                Row::ByKind(crate::tui::app::KindRow {
                    holder,
                    word: None,
                    pad: 2,
                })
            })
            .collect(),
        None => Vec::new(),
    };
    let mut needs = Vec::new();
    // Not the thing itself, as the needs page counts.
    trek_core::graph::Marks::new(s.len()).reach(&s.refs, &[t], |q| {
        if q != t {
            needs.push(q)
        }
    });
    needs.sort_by_key(|&v| std::cmp::Reverse(s.nar_size[v as usize]));
    let mut rows = vec![Row::Section(why)];
    rows.extend(notes);
    rows.extend([
        Row::Note(String::new()),
        Row::Section(format!(
            "what it needs, {}, all kept by them too",
            plural(needs.len() as u64, "path", "paths")
        )),
    ]);
    let total = needs.len();
    rows.extend(needs.into_iter().take(limit).map(Row::Path));
    (rows, (total > limit).then_some(total))
}

fn why(
    d: &Loaded,
    ex: &mut Option<Explorer>,
    facts: &Facts,
    base: &str,
    every_route: bool,
) -> Listing {
    let a = &d.analysis;
    let s = &d.snapshot;
    let Some(p) = s.lookup(base) else {
        return empty(GONE);
    };
    let e = ex.get_or_insert_with(|| Explorer::new(s));
    let w = e.why(s, a, &trek_core::report::current_holders(d), p);
    let mut rows = Vec::new();
    // What it's really about: who asked for it.
    let asked = trek_core::installed::asked_for(facts.places, p);
    if let Some(o) = &asked {
        rows.push(Row::Section(o.asked()));
    }
    // After the answer, what it is, in nixpkgs' words.
    let said = facts.described.and_then(|n| n.of(base));
    if let Some(n) = &said {
        rows.push(Row::Note(n.said()));
    }
    if asked.is_some() || said.is_some() {
        rows.push(Row::Note(String::new()));
    }
    if w.garbage {
        rows.push(Row::Note(GARBAGE.into()));
    } else {
        // What goes first, the headings: the engine's.
        let lay = trek_core::report::why_layout(d, &w);
        if let (Some(h), Some(head)) = (lay.first, lay.itself) {
            rows.push(Row::Section(head.into()));
            rows.push(Row::Holder(h));
            rows.push(Row::Note(String::new()));
        }
        if let Some(alone) = lay.alone {
            rows.push(Row::Note(format!("  {alone}")));
        }
        if let Some(head) = &lay.others_heading {
            rows.push(Row::Section(format!(
                "{head}, {}",
                trek_core::report::OTHERS_HOW
            )));
            // By kind, under the words of its "kept by", as the inspector.
            let groups =
                trek_core::report::by_kind(lay.others.iter().map(|&h| (a.holders[h].category, h)));
            let pad = groups.iter().map(|g| g.0.short().len()).max().unwrap_or(0) + 2;
            for (c, roots) in groups {
                for (n, holder) in roots.into_iter().enumerate() {
                    rows.push(Row::ByKind(crate::tui::app::KindRow {
                        holder,
                        word: (n == 0).then_some(c),
                        pad,
                    }));
                }
            }
        }
        if let (Some(h), Some(head)) = (lay.last, lay.running_heading) {
            rows.push(Row::Note(String::new()));
            rows.push(Row::Section(head.into()));
            rows.push(Row::Holder(h));
        }
        // Every route (`a`): the root, the end they share, what holds it.
        let all = (every_route && w.route.len() > 1)
            .then(|| trek_core::routes::all(&d.snapshot, w.route[0], p))
            .flatten();
        if let Some(r) = all.as_ref().filter(|r| r.count > 1) {
            rows.extend(every_route_rows(&d.snapshot, r, "the root"));
        } else if w.route.len() > 1 {
            rows.push(Row::Note(String::new()));
            rows.push(Row::Section("shortest route from a root".into()));
            // Asked for every route, and there's no more to show: why.
            if every_route {
                rows.push(Row::Note(match all {
                    Some(_) => trek_core::routes::ONLY_ROUTE.into(),
                    None => trek_core::routes::NO_ROUTE.into(),
                }));
            }
            rows.extend(
                (w.route.iter().zip(&w.depends_from))
                    .enumerate()
                    .map(|(i, (&v, &d))| Row::Step(v, w.route[0], d, i)),
            );
        }
    }
    rows.push(Row::Note(String::new()));
    rows.push(Row::Section(if w.direct_users.is_empty() {
        "nothing uses it directly".into()
    } else {
        format!("used directly by {}", count(w.direct_users.len() as u64))
    }));
    let total = w.direct_users.len();
    rows.extend(w.direct_users.iter().take(ROW_LIMIT).map(|&u| Row::Path(u)));
    (rows, (total > ROW_LIMIT).then_some(total))
}

/// The why page from a path (`W`): the answer, what it is, and the
/// shortest route from that path, or every route (`a`). What keeps it is
/// the why page from the roots, `w`.
fn why_from(
    d: &Loaded,
    ex: &mut Option<Explorer>,
    facts: &Facts,
    from: &str,
    base: &str,
    every_route: bool,
) -> Listing {
    let s = &d.snapshot;
    let (Some(a), Some(p)) = (s.lookup(from), s.lookup(base)) else {
        return empty(GONE);
    };
    let e = ex.get_or_insert_with(|| Explorer::new(s));
    let Some(route) = e.route_between(s, a, p) else {
        // The store changed under it.
        let no = trek_core::report::NoRoute::NotNeeded { other_way: false };
        return empty(&no.message(d, a, p));
    };
    // The answer, as every face words it (the title tells twins apart).
    let start = trek_core::report::start_called(d, a);
    let mut names: Vec<&str> = route.iter().map(|&v| s.display_name(v)).collect();
    names[0] = &start;
    let mut rows = vec![Row::Section(trek_core::report::through(&names))];
    if let Some(n) = facts.described.and_then(|n| n.of(base)) {
        rows.push(Row::Note(n.said()));
    }
    let all = every_route
        .then(|| trek_core::routes::all(s, a, p))
        .flatten()
        .filter(|r| r.count > 1);
    match all {
        Some(r) => rows.extend(every_route_rows(s, &r, &start)),
        None => {
            rows.push(Row::Note(String::new()));
            rows.push(Row::Section("shortest route".into()));
            if every_route {
                rows.push(Row::Note(trek_core::routes::ONLY_ROUTE.into()));
            }
            let steps = route.iter().enumerate();
            // Each step from the start, which is where `nix why-depends`
            // begins; the start itself, from nowhere.
            rows.extend(steps.map(|(i, &v)| Row::Step(v, a, (i > 0).then_some(a), i)));
        }
    }
    (rows, None)
}

fn needs(d: &Loaded, ex: &mut Option<Explorer>, base: &str, limit: usize) -> Listing {
    let s = &d.snapshot;
    let Some(p) = s.lookup(base) else {
        return empty(GONE);
    };
    let e = ex.get_or_insert_with(|| Explorer::new(s));
    let deps = e.dependencies(s, p);
    if deps.is_empty() {
        empty("it needs nothing else")
    } else {
        cap(deps.into_iter().map(Row::Dep).collect(), limit)
    }
}

fn building(d: &Loaded, ex: &mut Option<Explorer>, base: &str, all: bool) -> Listing {
    let s = &d.snapshot;
    let Some(p) = s.lookup(base) else {
        return empty(GONE);
    };
    let Some(drv) = build::recipe(s, p) else {
        return empty("no recipe (.drv) on this machine makes this path");
    };
    let e = ex.get_or_insert_with(|| Explorer::new(s));
    let (mut recipes, mut files) = (Vec::new(), Vec::new());
    for i in build::inputs(s, e, drv, all) {
        match i {
            build::Input::Recipe { path, result } => {
                recipes.push(Row::Recipe(path, result));
            }
            build::Input::File { path } => files.push(Row::Path(path)),
        }
    }
    if recipes.is_empty() && files.is_empty() {
        return empty("the recipe uses nothing else");
    }
    let mut rows = Vec::new();
    for (title, group) in [("other recipes", recipes), ("plain files", files)] {
        if group.is_empty() {
            continue;
        }
        if !rows.is_empty() {
            rows.push(Row::Note(String::new()));
        }
        rows.push(Row::Section(format!(
            "{title} ({})",
            count(group.len() as u64)
        )));
        rows.extend(group);
    }
    (rows, None)
}

fn needs_all(d: &Loaded, ex: &mut Option<Explorer>, base: &str) -> Listing {
    let s = &d.snapshot;
    let Some(p) = s.lookup(base) else {
        return empty(GONE);
    };
    let e = ex.get_or_insert_with(|| Explorer::new(s));
    // Never cut short, as it's a list to copy from; but a thing isn't one of
    // its own needs.
    let all = e.closure_list(s, p);
    let rows: Vec<Row> = all.into_iter().filter(|&v| v != p).map(Row::Path).collect();
    if rows.is_empty() {
        return empty("it needs nothing else");
    }
    (rows, None)
}

/// The why page's every route: how many, the end they share, and what
/// holds its top, the most routes first. Going further up is `w` on one.
fn every_route_rows(
    s: &trek_core::store::Snapshot,
    r: &trek_core::routes::AllRoutes,
    start: &str,
) -> Vec<Row> {
    let mut rows = vec![
        Row::Note(String::new()),
        Row::Section(r.heading_from(s, start)),
    ];
    // The root, how it's joined to the end every route shares, that end.
    rows.push(Row::Step(r.root, r.root, None, 0));
    rows.push(Row::Note(format!("  ⋮ {}", r.via())));
    rows.extend(
        r.ending
            .iter()
            .enumerate()
            .map(|(i, &v)| Row::Ending(v, i + 1)),
    );
    rows.push(Row::Note(String::new()));
    rows.push(Row::Section(r.held_heading(s)));
    rows.extend(r.held_by.iter().map(|&h| Row::HeldBy(h)));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_filter_looks_among_every_sharing_group() {
        let d = trek_core::fixture::loaded();
        let g = trek_core::sharing::Group {
            bytes: 1,
            paths: 1,
            biggest: 0,
        };
        let mut sh = Sharing::default();
        sh.groups = vec![g; GROUPS_SHOWN + 5];
        let groups = |limit| {
            let (rows, _) = all_roots(&d, Some(&sh), limit, true);
            rows.iter().filter(|r| matches!(r, Row::Group(_))).count()
        };
        assert_eq!(groups(ROW_LIMIT), GROUPS_SHOWN);
        assert_eq!(groups(ALL), GROUPS_SHOWN + 5);
    }

    #[test]
    fn what_a_root_that_frees_nothing_needs_leaves_itself_out() {
        let d = trek_core::fixture::loaded();
        let (a, s) = (&d.analysis, &d.snapshot);
        let h = a
            .holders
            .iter()
            .find(|h| !(0..s.len()).any(|v| a.owner[v] == h.target))
            .expect("a root that frees nothing");
        let base = s.base_name(h.target).to_string();
        let (rows, _) = frees(&d, &base, h.category, ALL);
        let paths: Vec<u32> = rows
            .iter()
            .filter_map(|r| match r {
                Row::Path(p) => Some(*p),
                _ => None,
            })
            .collect();
        // As the needs page counts: what it needs, not the thing itself.
        assert!(!paths.contains(&h.target));
        let (needs, _) = needs_all(&d, &mut None, &base);
        let listed = needs.iter().filter(|r| matches!(r, Row::Path(_))).count();
        assert_eq!(paths.len(), listed);
        let said = format!("{} paths", paths.len());
        assert!(
            rows.iter()
                .any(|r| matches!(r, Row::Section(x) if x.contains(&said)))
        );
    }

    #[test]
    fn every_level_of_what_needs_nothing_says_so() {
        let d = trek_core::fixture::loaded();
        let s = &d.snapshot;
        let leaf = (0..s.len() as u32).find(|&p| s.refs.succ(p).iter().all(|&r| r == p));
        let base = s.base_name(leaf.unwrap()).to_string();
        let (rows, _) = needs_all(&d, &mut None, &base);
        assert_eq!(rows, vec![Row::Note("it needs nothing else".into())]);
    }

    #[test]
    fn running_programs_cut_short_say_how_many_there_are_in_all() {
        // One running program keeps what nothing else does; the fixture's
        // own shares glibc with the system.
        let l = trek_core::fixture::loaded();
        let s = &l.snapshot;
        let garbage = (0..s.len() as u32).find(|&p| l.analysis.mask[p as usize] == 0);
        let mut roots = l.roots.clone();
        let mut alone = roots
            .iter()
            .find(|r| r.link == "{censored}")
            .unwrap()
            .clone();
        alone.target = s.full_path(garbage.expect("a garbage path"));
        roots.push(alone);
        let d = Loaded::from_parts(l.snapshot, roots, l.system);
        let c = Category::RunningPrograms;
        let all = d.analysis.holders.iter().filter(|h| h.is(c)).count();
        let held = |rows: &[Row]| rows.iter().filter(|r| matches!(r, Row::Holder(_))).count();
        // Both lists have room: nothing is left out.
        let (rows, truncated) = category(&d, c, 1);
        assert_eq!((held(&rows), truncated), (2, None), "{rows:?}");
        assert_eq!(all, 2);
        // Both cut short: the total is of both, not of the first alone.
        let (rows, truncated) = category(&d, c, 0);
        assert_eq!((held(&rows), truncated), (0, Some(all)), "{rows:?}");
    }

    #[test]
    fn a_kind_lists_its_own_roots() {
        let d = trek_core::fixture::with_a_result_of_the_running_system();
        let a = &d.analysis;
        let (rows, _) = category(&d, Category::BuildResults, 100);
        let held: Vec<usize> = rows
            .iter()
            .filter_map(|r| match r {
                Row::Holder(h) | Row::ByKind(crate::tui::app::KindRow { holder: h, .. }) => {
                    Some(*h)
                }
                _ => None,
            })
            .collect();
        // Cowsay's result, and the system's: a root of its own, the
        // generation it is being another, so it frees nothing alone.
        assert_eq!(held.len(), 2, "{rows:?}");
        assert!(
            held.iter()
                .all(|&h| a.holders[h].category == Category::BuildResults)
        );
        assert!(held.iter().any(|&h| a.holders[h].held_elsewhere));
    }
}
