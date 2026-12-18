# nix-trek: design

A terminal app that makes a Nix system **legible**. You open it and see what is
on the machine, why each thing is there, what changed, and what happens if
you remove it. You don't have to piece that together from a dozen commands.

## Start here

This is the design of nix-trek: what it does, how it decides what to show,
and why. It's written for anyone changing the code. The
[README](README.md) says how to use the app; [CONTRIBUTING](CONTRIBUTING.md)
says how to work on it; [docs/json.md](docs/json.md) is the JSON contract.

How it's organised:

- **Sections 1 to 4: the product.** The question every screen answers, who
  it's for, the exact meaning of every size (section 3: read it before
  touching a number), and the name.
- **Sections 5 to 9: what you see.** Layout, each page, the commands and
  their output, glyphs and colours.
- **Sections 10 to 14: how it's built.** The architecture (section 10:
  two crates, where each kind of data comes from, why the database is only
  ever read), performance budgets, drawing, the dev setup, permissions.
- **Sections 15 to 17: the record.** The update preview, the decisions made
  and still open, and what was built when.

Sections that carry a date are a decision log: they say what was decided
that day and why. A later section can refine an earlier one; where they
differ, the later one and the code win.

## Design rules

What every screen, and every line of the CLI, is checked against. The
sections below argue each one; this is the list to hold a change up to.

1. **Answer first.** A page leads with its verdict ("frees nothing alone",
   "every route goes through…"); the evidence follows.
2. **Plain words.** Written for someone new to Nix: no jargon where a
   word will do, and the Nix term beside it when it matters.
3. **Hierarchy is a staircase.** What needs what is drawn indented, each
   step under the one that needs it (`└`, `├`, `│`), never as flat lines
   or arrows side by side (section 7, "the route is a staircase").
4. **Shape says what a thing is; colour says its state.** One glyph per
   kind everywhere; green kept, yellow shared, red garbage, blue current,
   purple the accent and new. Colour is never decoration (sections 5, 9).
5. **It works without colour.** Nothing is told apart by colour alone: in
   256 colours and with `NO_COLOR`, shapes and words still carry it.
6. **Nothing blank, at any size.** From 60x16 to 320x75 every panel
   earns its space and none is cut; panels that can grow share the room
   (section 6).
7. **Words are cut at a word,** never through one; names and paths lose their
   middle, prose its end.
8. **Never lie by omission.** If Nix would list it, nix-trek shows it,
   folded if need be, never dropped; an estimate says it's one.
9. **One question, every face.** The app, the CLI's text, piped lines and
   JSON say the same thing, from the same engine.
10. **Read-only until a key says otherwise.** Anything that changes the
    system shows every command first and asks.
11. **Fast.** The budgets in section 11 are requirements.

---

## 1. The one question

> **What is on my system, why is it there, and what happens if I change it?**

Every screen and every command answers part of that question. A feature
that answers a different question (managing config, running deployments,
editing modules) is out of scope. This rule is what keeps nix-trek from
growing into a NixOS management suite.

**It is a query engine with several faces, not a TUI with a `--json`
flag.** The full-screen app is the face most people will see, but every
answer it shows is also available as a command, in text or JSON, for
scripts, agents and desktop widgets (section 8).

A second tool, an **assertion tool** for agents and CI,
asks a different question (*does this built config contain what I
intended?*). It stays separate for now, but it will use the same query
layer. Whether it becomes `nix-trek check` or its own binary is an open
question (section 16).

### Who it is for

| | Newcomer | Operator | Other programs |
|---|---|---|---|
| Wants | a mental model: what a root, generation or closure *is* | answers fast: what is big, what is safe to delete | the same facts, as data |
| Served by | the three-layer picture, plain words, the command strip | the overview, sizes that add up, one-key actions | `nix-trek <query> --json`, `--watch` |
| Risk if we ignore them | it's another tool full of jargon | it's a tutorial they outgrow | they scrape our text output, and break |

Design for the newcomer first, but never slow the operator down. That means
explanations sit one key away, not on screen by default.

---

## 2. What makes it different

These are the product:

1. **Sizes that add up.** Shared space goes to no single root, so the
   breakdown sums to the store total.
2. **Why is this here?** Start from any path and list its *direct users*.
   Each one expands upward, collapsed by default, with route counts. You
   never get a wall of repeated full routes.
3. **What if I remove it?** An *impact estimate*: what it frees on its own,
   what it shares and with whom, and what holds it. It is labelled an
   estimate, and it is **GC impact** (what gc could delete), never passed
   off as configuration impact (what a rebuild without it would drop).
4. **GC roots attributed to a cause.** *"`~/repos/x/result`: your build
   output, pins 300 MiB"*, with `/proc` noise grouped away. Each
   attribution says how sure it is: **known** (Nix's own naming),
   **inferred** (guessed from a name like `result` or `.direnv`), or
   **unknown**.
5. **Typed store entries.** Package, systemd unit, data, profile, or
   unknown, each with a confidence level.
6. **Declared at.** A package maps back to the module files that added it,
   as a *set* of origins, each with a confidence. One package can have
   several (your `systemPackages`, a service's `package` option, a desktop
   module). File level first; line level only if a prototype shows it can
   be done. Incomplete attribution is shown as incomplete.
7. **The command behind every view.** `c` opens it in a dialog: what it
   does, what each part means, whether it changes anything, and where its
   answer differs from nix-trek's. ⏎ (or `y`) copies it; `c` again or Esc
   closes, so the key that opened it never copies by surprise. The
   tool teaches Nix instead of hiding it. Copying says where the text went:
   "copied" only when a clipboard program (pbcopy, wl-copy, xclip, xsel)
   or tmux took it; when the terminal could only be asked (OSC 52, which
   some ignore), it says that, and the dialog stays open so the command
   can still be read. Over SSH, the far machine's pbcopy or wl-copy isn't
   used. In GNU screen, which passes no such request on and prints a long
   one over the app, the terminal isn't asked. Only STY says it's screen:
   tmux often sets TERM to screen as well, and over ssh or under sudo
   neither STY nor TMUX comes along, so there the terminal is still asked.

### Closures and roots: what must be covered

Browsing closures and finding what holds disk space are core jobs, so the
coverage has to be complete. The confusions people run into while doing
these jobs are the acceptance tests.

#### Must do

| Capability | Where |
|---|---|
| browse any closure; hjkl navigation; search, sort, yank a path | store view (section 7) |
| why does X depend on Y, from the selection | why tree: direct users first, collapsed |
| three sizes, labelled: alone; with everything it needs; **frees alone** (the cost of this path on top of everything else, from the dominator tree) | every card and list |
| build-time graph as well as run-time | BUILD and RUN on the package card |
| **anything, even unbuilt** (`nixpkgs#hello`) | the CLI backend: evaluate, then query the closure (the DB only knows what's on disk) |
| **remote stores** ("how big is this before I download it?") | a separate **closure inspection** mode through the CLI backend with `--store https://cache.nixos.org`: paths, references, sizes, availability. Not a degraded local mode: roots, generations and garbage don't exist there, so those views don't appear |
| which roots hold the space, sized, adding up to the total | roots view |
| start from one path instead of all roots; size thresholds | closure query; thresholds that adapt and never hide everything |
| **real disk use with an optimised store** (identical files hard-linked, so summed sizes overstate disk use) | detect `auto-optimise-store`, or files already shared in `/nix/store/.links` (`nix store optimise`); show "Nix size" and "on disk", labelled |
| **the whole picture: who holds what, and who shares with whom** | the sharing map in the roots view (below) |

#### The sharing map

The whole-store view people otherwise get from a graph picture, as a list
you can open. It sits at the bottom of the roots list (Space leads there): first every root with
a bar (▓ what it frees alone, ░ dim, what it keeps with other roots, to
scale with the biggest root), then the space several roots keep together,
grouped by **exactly** which roots. "Shared", and yellow, mean one thing
everywhere: kept by more than one *kind* of root. A group kept only by
system generations is green, as its paths are on the map; one that a
generation and a dev shell keep is yellow (2026-12-14: the groups were
all yellow and called "shared", so system-path was green on the map and
yellow here).

```
 ROOT                               ▓ alone ░ shared  frees alone  with deps
 ◉ system, generation 6 (current)   ▓░░░░░░░              8.5 MiB    1.1 GiB
 ◉ your profile, generation 6       ▓                     1.7 MiB   74.7 MiB

 kept together, by which roots   ❯ kept with the selected root  paths  size
 ❯ ■ system 1–4, 6 + running programs (80 paths)               134    351 MiB
   ■ system 1–4, 6                                             248    243 MiB
 ❯ ■ system 1–4, 6 + your profile 1–6 + dev shell                4   42.3 MiB
```

- **Built (2026-12-10).** Every live path is keyed by the set of roots
  that reach it in the gc graph. Paths one root reaches are what it frees
  alone; each distinct set of two or more is a group, named by who keeps it
  (2026-12-13: it was named after its biggest path, "nixpkgs + 2,179
  paths", which read as one path plus extras); the biggest path is on
  its card. Removing every root of a group, and nothing else, frees it;
  removing only some frees none of it.
- **Running programs count as one root.** Keyed one by one they split every
  group by which programs happen to map which library (the VM had 92).
  Together they say what matters: part of this is in use and stays until
  those programs exit. The group lists the programs.
- The cursor on a root marks its groups with ❯, and its card says "shared
  in N groups". Enter on a group opens its page: the roots that keep it,
  the running programs that use it, its paths biggest first.
- Labels stay short: generations as runs ("system 1–4, 6"), other
  roots by kind and count ("dev shell", "2 build results"), joined by
  "+". The group's card and page name every root. (2026-12-14: they were
  "system gens 1–4, 6, your…", so most cut alike, and "81 in use by
  running programs" read as generation 81; now "running programs (81
  paths)". Where even that doesn't fit, a row says only whose,
  "system + your profile + dev shell", so rows cut apart.)
- Computed off the first frame, in the background: 21–23 ms and 4.7 MiB of
  heap at 100k paths and 300 roots (27k groups), walking the graph for 64
  roots at a time (`graph::reach_many`); one walk per root took 110 ms. Root sets are bits in one
  flat array; one vector per group cost 48 MiB.
- `nix-trek together` prints the same map; `--json` lists every group with
  every root.
- Checked against brute force (which roots reach each path) on 200 random
  stores with cycles, nested roots and running programs.

#### Confusions that become acceptance tests

Each one is a test on the dev VM's seeded store: the screen must answer it
in one look.

| Confusion | Our answer |
|---|---|
| why-depends as 53 full routes of ~200 characters, the deciding line last | direct users first, collapsed, verdict line on top |
| "what is actually big across the store?" needed hand-written SQL | overview of the whole store, sizes that add up |
| trees that repeat paths and show self-references | each path once; repeats say "shown above" |
| one shape meaning "root" or "package" depending on a flag | one glyph per kind, in every mode |
| group labels that "may or may not have a meaning" | bundles named biggest member + count |
| 41.7 GB of garbage paths never shown | garbage is the headline when there is any |
| a 506 MB shared system shown as 19 B, 18 B, 35 B… | "frees 52 MB alone; 506 MB shared with /run/current-system" |
| `{filtered out}`, `{transient}` unexplained | thresholds adapt; running programs named |
| `1m ago` meaning one month | plain ages: `1 month` |

### Rules for the commands we show

1. **New CLI first** (`nix path-info`, `nix store gc`, `nix why-depends`).
   **Old CLI only when the new one can't do the job** (`nix-store --gc
   --print-roots`, `--print-dead`, `-q --referrers`), with a note saying so:
   *"nix-store is Nix's older command set, still current: the newer `nix`
   has no equivalent"*. Not "old CLI": a newcomer reads "old" as "don't
   use". In text the note is said once, under the commands, not after each
   (`why` lists two); the app explains one command at a time, and JSON
   keeps it on each (2026-12-18).
2. **Runnable on this machine.** The new CLI is still behind
   `experimental-features = nix-command`. If it isn't enabled here, a copied
   `nix path-info …` just fails. So we check `nix config show
   experimental-features` at startup; if the feature is off, the command is
   shown with `--extra-experimental-features nix-command` added, and a one-line
   hint about how to enable it for good. A command that reads a flake, or a
   profile (which may hold something from one: `nix profile list`, `history`,
   `rollback`), gets `'nix-command flakes'` when flakes are off. On Linux but
   not NixOS, sudo's own PATH tends to leave Nix out (Ubuntu's
   `secure_path`), so a program run with sudo is named by where it is, as
   nix-trek runs it. Run as root, nix-trek puts sudo in front of nothing.
   Written as this Nix version takes it: `nix profile
   add` from 2.30 (`install` before, and in Lix, whose versions start at
   2.90); `nix flake update INPUT --flake DIR` from 2.19, and before it and
   in Lix `nix flake lock --update-input INPUT DIR` (`nix flake update DIR`
   for every input).
3. **Honest about being an equivalent.** We read the store from SQLite, not
   by running the command we show. So the dialog says "same answer as" rather
   than implying we ran it. A test runs every shown command on the dev VM and
   checks it gives our answer.
4. **A pipeline when no single command exists**, said plainly: *"no single
   Nix command; this is the pipeline"* (for example, the store total via
   `nix path-info --all -s | awk …`).
5. **Where the new CLI has no counterpart at all,** show the tool that owns
   the job: `nixos-rebuild`, `nix-collect-garbage -d` (old generations).
6. **When Nix can't give our number, the closest command that helps**, and
   what it can't tell you. "Only system generations keep 859 MiB" has no
   Nix command, but `nixos-rebuild list-generations` lists them; the dialog
   shows that and says the size is nix-trek's own calculation. "No command"
   alone is true and useless.
7. **Say what it changes.** Every command shown is marked "only reads" or
   says what else it does. Nix's root search deletes root links whose
   target is gone: `--print-roots`, `--print-dead` and `--query --roots` all
   do it (checked on Nix 2.31), so those say so.
8. **Commands that list generations without root.** `nix-env
   --list-generations` takes the profile's lock and fails on root-owned
   profiles, so system generations use `nixos-rebuild list-generations`
   (NixOS) or `nix profile history --profile …`.

---

## 3. Data model and accounting

The product joins three worlds that Nix keeps apart. A store path can be
referenced by another path, kept by a GC root, and introduced by a NixOS
module, and **those are three different relationships**. Naming them stops
one from passing for another.

### Entities

| Entity | What it is | Key relationships | In iteration 1 |
|---|---|---|---|
| **Store path** | one entry in `/nix/store`, with a size (`narSize`) | references (run-time deps), deriver (`.drv`) | ✓ |
| **GC root** | a link Nix treats as "keep this" | target path, kind, attribution, link location | ✓ |
| **Holder** (a root, on screen) | every root link of one kind pointing at the same path, as one unit: what one way of removing them removes | target, kind, links; the unit "frees alone" is computed for | ✓ |
| **Generation** | a numbered link of a profile | profile, root, store path | as roots |
| **Process** | a running program holding paths | GC roots (`/proc/<pid>/…`) | as roots, named with `--sudo` |
| **Package** | what people mean by "firefox": one or more store paths | store paths, **origins**, dependencies | later |
| **Origin** | why a package is in a configuration | option, module file, confidence | later |
| **Snapshot** | one reading of all of the above | read time per source, backend, completeness (`limits`) | ✓ |

### Three kinds of relationship

| Kind | Examples | Source of truth |
|---|---|---|
| **Nix** | path references path; output built by `.drv` | the store database |
| **System** | root keeps path; profile has generation; process holds path | `--print-roots`, profile links, `/proc` |
| **Configuration** | module declares package; option set in file | evaluation (`definitionsWithLocations`) |

### Sizes: exact definitions

| Measure | Definition | Shown as |
|---|---|---|
| **alone** | the path's own `narSize` | `4 MiB alone` |
| **with deps** (closure) | the path plus every path it references, transitively, each counted once | `38 MiB with everything it needs` |
| **garbage** | not reachable from any root through gc's graph: references, plus `.drv` of live outputs (`keep-derivations`) and outputs of live `.drv`s (`keep-outputs`) | `garbage (gc would free)` |
| **kept by one kind** | live, and reachable from roots of exactly one kind | `system generations`, under a "kept by one kind of root" heading |
| **shared** | live, and reachable from roots of two or more kinds | `shared by 2+ kinds of root` |
| **frees alone** (of a holder) | paths that become garbage if **all** of the holder's links go and nothing else changes: exactly the paths the holder's target dominates, from a virtual node pointing at every holder | `frees alone 131 MiB` |
| **recipes** (of a holder, 2026-12-14) | of what it frees alone, what isn't in its closure: the `.drv` recipes gc keeps with it (and, with `keep-outputs`, what they were built from). Frees alone can be more than with deps, by exactly this; a review read "frees 1.4 GiB, with deps 1.2 GiB" as a bug | `of it recipes 220 MiB`; `recipes_bytes`, and how many, `recipes_paths` ("36 paths, 1,601 recipes") |
| **frees if holders removed** (of a path) | paths that become garbage if every holder that reaches the path goes | impact query, always labelled *estimate* |

`only` + `shared` + `garbage` partition the store, so they add up to its total
by construction (a test checks it on real stores). Two links of one kind to
one path are one holder (a generation and `/run/current-system`, a project's
links): removing one of them frees nothing, and the screen says so. Links of
two kinds to one path are two holders, each freeing nothing alone, and each
names the other ("same path as build result ~/result"); what removing both
frees is their group on "kept together" (2026-12-16, see below).
A generation follows that rule on every page and in `--json` alike: deleting
it frees nothing while any other link keeps it (a twin generation, a
`result` link, a gcroot). Only /run's links to the running and booted
system, and Home Manager's to its current generation, don't count: they
follow the generation (`history::frees_alone`).

### Two kinds of impact, never confused

- **GC impact**: what gc could delete if a root disappeared. Computed
  exactly from the store as it is. This is what iteration 1 shows.
- **Configuration impact**: what would go if you removed a declaration and
  rebuilt. Much harder: another module or service may still use the
  package. Not computed yet; when it is, it will be its own number with
  its own label.

### Disk use: three different numbers

1. **Logical size**: the sum of `narSize`. What Nix reports; what
   nix-trek shows today.
2. **Allocated size**: unique filesystem blocks. Lower than (1) when
   `auto-optimise-store` hard-links identical files between paths.
3. **Reclaimable by removing a root**: a share of (2). When files are
   hard-linked across paths, attributing blocks to one root is an
   estimate, so it is labelled as one.

Iteration 1 shows (1) and raises a `hard_links` limit when the store is
optimised. (2) and (3) come later.

---

## 4. Name

**`nix-trek`, kept for now.** It's free on GitHub and it fits the core
interaction: you *trek* through the graph (store → package → who uses it →
which root holds that), and the breadcrumb trail at the top of the screen is
literally your trek. The trail is an important UI element (section 6), so
the name has earned its place.

Other candidates if it stops fitting:

| Name | Pitch | Concern |
|---|---|---|
| `nix-trek` | journey through the graph; the trail is the UI | "trek" hints at travel more than insight |
| `rootline` | everything is explained by what roots hold it | sounds like a utility, not a place you explore |
| `nixlens` / `nix-scope` | seeing inside | small repos already use both names |
| `nix-atlas` | a map of your system | a 2★ repo exists; "atlas" is overused |

Revisit once the overview screen exists. The right name usually comes from
what people say when they first see it.

---

## 5. Interaction ideas

The UI ideas we're building on, and what each one becomes here.

| Idea | What it becomes in nix-trek |
|---|---|
| one big detail pane beside the list; every action one key, listed at the bottom | the **Inspector**: whatever is selected, anywhere, gets a full card on the right |
| `:` to jump anywhere; `/` to filter any list; Enter drills down, Esc goes back; breadcrumbs | `:` is a **palette for questions** (`:which pg_isready`, `:why zlib`); the breadcrumb becomes the **trek trail** |
| dense but calm screens; rounded boxes with titles in the border; gradient meters; braille graphs; themes; mouse support | the **pulse bar**: one meter for the whole store (live / shared / garbage), used as a headline, not as decoration |
| personality; one hero element; animation that *means* something; theming as a feature | boxes leave the map as Nix deletes them: animation only while something is happening, and it shows progress |

### Principles

- **Calm by default, dense on demand.** First screen: under ten numbers. You
  drill in for the rest.
- **One selection, many lenses.** Selecting something updates the Inspector,
  the trail and the command behind `c` together. Same idea as the "selected
  item highlighted in all three columns".
- **Colour encodes state, never decoration.** Live, shared, garbage, current
  and at risk each get a fixed colour. Nothing else is coloured.
- **A shape never changes meaning**. One glyph per
  kind, in every view.
- **Motion means work.** Spinners turn, and boxes leave the map, only while
  Nix is doing something. Nothing moves when idle.
- **A wait says how long, when it can.** A preview downloads nixpkgs first
  (`nix flake prefetch`, read as it goes from Nix's own log:
  `progress.rs`), with a bar of how much has come: of what the server says
  it will send, or of about 45 MiB when it doesn't (GitHub), never full
  until done. Then Nix reads your config, which can't say how far along it
  is: the seconds so far, not a made-up bar. The CLI prints the same on
  its one line.
- **Read-only until you press a key that says otherwise.** Destructive
  actions always show a preview of what gets freed, plus the exact command.

---

## 6. Layout

```
 ① nix-trek  1 home  2 installed  3 generations  [4 space]  5 config    4.8 GiB · 3.1 GiB garbage · NixOS
╭ ② space › system generations ────────╮╭ ⑥ MAP ───────────────────────────────╮
│ ③ LIST  ■ system generations 864 MiB ││ ███████████████ ████████ █████ ███    │
│         ■ garbage            3.1 GiB ││ ███████████████ ▓▓▓▓▓▓▓▓ ████ ▓▓▓    │
│                                      │╰───────────────────────────────────────╯
│                                      │╭ ④ inspector ─────────────────────────╮
│                                      ││ everything about the selection        │
╰──────────────────────────────────────╯╰───────────────────────────────────────╯
 ⑤ ↑↓ move  ⏎ open  esc back  w why  f frees  / filter  o sort  c nix commands  ? help  q quit
```

**Nothing moves (decided 2026-12-10).** The panes are in the same place on
every page, home included, and their sizes depend only on the terminal's:
the list you move in on the left, what it means on the right. Before, home
had its map on top and every other page at the bottom, panes resized to
their rows, and Enter on home jumped to another tab; it felt jarring. So:

- Going in and out changes what the panes say, never where they are. A
  test walks through the pages and checks the edges. Home's map alone
  is as tall as installed and config leave it (2026-12-17): the column
  split stays, the map's foot doesn't, since home is a picture to look at
  and blank space under fixed panels looked worse than a map that grows.
- Enter or → goes in, Esc or ← comes back, in the same tab, to the row you
  left. Only `1`–`5` and Tab change tabs; Esc never does.
- Under 96 columns the map is above the list, on every page, and `i` swaps
  it for the inspector. Except comparing two generations (2026-12-14):
  there the map starts hidden, since on top of a long list of changes it
  left six rows at 80x24; `m` shows it, and from then on it's yours to
  hide.
- `m` hides the map on every page that has one (not Home, a search's ways
  in, or the config's file), until pressed again. Its room goes to the
  inspector, or to the list when the inspector is hidden too: `m` then `i`
  leaves the list alone on the screen.
- The key bar names both: `i hide inspector` and `m hide map` on a wide
  screen (narrow, `i map` / `i inspector`). Of the keys a full bar drops,
  `o sort` now goes before them; the help's key list has every key,
  `home`/`end`, `⌫` and shift-tab included.
- On a wide screen what's inside the selection sits beside the inspector:
  the biggest paths it needs, or what a generation changed.
- Where lists used to fill the screen, a short one now leaves room under
  it. That is the price.

**No dead space, at any size (decided 2026-12-10).** Home's first version
was a text card per page: nine lines on a 320×75 screen. The rules since:

- **Show, then say.** The first thing on home is a picture of the store.
- **A bigger screen shows more, not wider.** Words take the room they
  need; the map takes the rest, with as many boxes as are still visible
  at that size. Home always has the map and one list; from 96 columns also what's
  installed, and on the biggest screens the biggest paths. (A chart of
  when things arrived was tried and dropped: one big install flattened
  the rest, and it answered no question.)
- **Bars fill the gap between a name and its number,** so the eye has
  something to follow, where there's room; names come first. A bar is to
  scale with the biggest of its kind on the page: roots with roots, paths
  with paths.
- **Every page gets a map of what it is about:** the
  store (space, roots), what a path needs, what removing a root frees,
  what's already here for a build. The cursor lights up its part.
- **Looked at, in colour, before it's called done:** `scripts/shot.py`
  turns a snapshot into a picture at any size. A test fails when home is
  less than 40% full at any of seven sizes.

**Home's status: a glance, then a line each (decided 2026-12-15).** Each
status item was a headline and a sentence or two: five items took 17
lines, read like a wall of text, and pushed the generations down. Now:

```
╭ status ───────────────────────────────────────────────────────╮
│ system   NixOS 25.11 · running 7 · booted 2                   │
│ store    ██████████████████████▓▓▓░░░░░░░ 8.4 GiB · 2.0 GiB … │
│ history  12 generations · newest 2 days ago                   │
│                                                               │
│ ▲ NixOS 25.11 gets no more updates                            │
│   Its security fixes stopped 5 months ago. See what a newer   │
│   release would change, before you move to it.                │
│ ▲ 2.0 GiB of garbage to clean up                              │
│ → 8 older generations you could do without                    │
```

- **The glance** is three lines to take in before reading: what runs, the
  store as a bar of kept, shared and garbage (solid, like the map; the
  map's fills without colour), and how many generations. It repeats no
  warning: the items say those. Only when the list has 16 rows; on a
  smaller screen the map above already is the glance.
- **A line per item; the selected one says what it means,** under it,
  the way an inspector would (home has none). The cursor starts on the
  first, so the most important one is explained.
- The release's name ("NixOS 25.11") is the engine's
  (`report::os_name`), so the header, `status` and its JSON
  (`system_generation.release`) say the same.

**From a review on another machine (2026-12-15):**

- **Sizes never take four digits:** 1015 MiB reads "0.99 GiB", so it
  isn't taken for more than the "1.0 GiB" above it in a sorted column.
- **What's cut, is cut where it says least.** A name keeps both ends
  (`ellipsize`); prose after it is cut at a word (`cut_words`), so a
  description doesn't read "the usability…earcher"; an option loses its
  first parts (`dotted`): "…services.gnome-grid-refresh.description",
  where the middle was the part that told it apart.
- **No two rows read the same.** Two paths of one name (a rebuild, a
  `.drv` built twice) carry the start of their hash, "vscodium 1.143
  1a2b…", as Nix's own paths do, when both are in one list: twins are
  the list's, not the store's (`store::shared_names`). Changed
  2026-12-18: the app gave a hash to any name another path in the store
  had, so "curl-8.20.0  kjb8…" stood alone in a list with nothing to
  tell it from, a string that explained nothing. Now the app's
  selectable lists give no hashes at all: names stand alone, and the
  inspector's full store path tells lookalikes apart. Panels you can't
  select in (home's and a list's "biggest paths", the inspector's
  "biggest") give one only to two rows of the panel that share a name
  (`Snapshot::twin_hashes_among`); the CLI's lists, as before, by the
  list. The CLI's notes about a name that matched more than one path
  still tell them apart by the whole store, as it's the store's paths
  the name matched.
- **The installed page opens biggest first** (2026-12-17), as its "takes
  up" column says what's worth knowing; `o` then sorts by name and by
  where it comes from. Names sort as people read them: `R` among the r's,
  not before every lowercase name, as byte order put it. The CLI's text
  goes biggest first too; its JSON and piped lines stay by name.
- **Home's installed panel lists the biggest first:** when only some fit,
  the first of the alphabet was the least worth naming. (Superseded
  2026-12-17: it counts, see "Home: a panel a tab".)
- **`impact` says what its number is:** removing the roots frees all they
  keep, so when that's more than the path, it says the path's own size
  too, and the 2.8 GiB isn't booked against chromium's 1.7 GiB.
- **"Shared" means one thing:** kept by two or more *kinds* of root, as
  `status` counts it. The command listing what two or more *roots* keep
  was `shared`, so "667 MiB shared" in `status` met "1.5 GiB" under the
  same word; it's `together` now, as the app's "kept together" and its
  JSON's `kept_together_bytes` already were. `shared` still runs it, so
  no script breaks; its groups' last column (`shared` / `kept`) already
  meant what `status` means.
- **A root is one kind of link to one path** (2026-12-16). A profile's
  generation that `~/trek-roots/huge-system` also pointed at was one root,
  listed under profile generations as freeing 21.5 GiB, while the overview
  put that space under "shared by 2+ kinds" (profile generations: 14.8 MiB)
  and the cleanup said deleting the generation frees 0 B. All three were
  true of something different: the merged root was nothing any one action
  removes. Now links are grouped by path *and* kind, so the generation and
  the result are two roots, both 0 B, grey, each naming the other; the
  21.5 GiB is their group on "kept together", where what two roots keep
  between them belongs. The overview, the roots pages, `f`, the cleanup
  and `--json` now say the same. `f` pages carry the root's kind, as two
  roots can point at one path; a path is named by its likeliest root (a
  generation over a result, anything over a running program,
  `report::root_at`). No `schema` bump: no field was renamed or removed,
  and `frees_alone_bytes` now means what it always said.
- **Every kind in "kept by" can be traced to a root** (2026-12-16). A
  path kept by a profile generation that `~/result` points at too read
  "profiles + … + running": the column cut a word to fit, and the
  inspector named the generation alone, as one root is named by its best
  link. Now the column never cuts a kind: it shows those that fit and
  "+1" for the rest, and is 30 wide from 120 columns, room for three. A
  path's roots are listed by kind under the column's own words, in the
  inspector, the why page and `nix-trek why`:
  ```
  profiles  ◉ your bench, generation 2 (current profile)
  builds    ◆ build result ~/trek-roots/huge-system
  running   ◆ vhs-0.10.0 (in use)
  ```
  so whatever "+1" hides is on the left. A first try put a root's links
  of other kinds on a dim "also …" line under it: dim read as "doesn't
  count", and "(in use)" never said "running"; a second listed them under
  each kind with "· same root as profiles", until a root became one kind
  of link (above), which leaves nothing to note.

**The map** is a squarified treemap: a box's area is its size, its colour
its state. Good for "what dominates", poor for exact comparison, so the
boxes carry sizes and the lists keep the ranking. On a needs or build
page it follows direct / all; *direct* draws each thing at its own size,
since "with deps" sizes overlap (3.5 GiB of boxes for a 1.1 GiB system)
and "adds" leaves half of them out. The whole store's two sides are
headed as the CLI's status says them: "garbage 31.4 GiB" and "kept 1.7
GiB (126 MiB shared)", the shared part in its colour, so the kept side
doesn't read as the space list's "kept by one kind of root" (until
2026-12-18 "kept · 1.7 GiB"). One thing selected, one thing
highlighted (lighting up what it needs too was tried, and read as a bug);
only where a row is a group, on Space and the roots list, does the whole
group light up. On the roots list, "what running programs use" lights
up everything they keep, shared or not. A box with no room for its size and a readable name (all
of it, or eight letters) is not drawn: one line at the bottom, always in the same place, counts
what's left out and its size ("+ 524 smaller · 244 MiB"; narrower, "+ 524 smaller" or
"+ 244 MiB", never a bare "+ 524"; a box of the rest says "123 paths" whole or nothing), and shows the
selected thing when it is one of those, counted apart from the rest
("⌕ zlib 144 KiB  + 3 more · 1.2 MiB"; with nothing else, nothing more). A package of several
paths (bind as host and man) is named the same way when none of its parts
has a box: "⌕ bind 9.20.23  263 KiB", its parts here together, by the
name its row has (2026-12-17; only one path was found before, so bind lit
nothing and said nothing).
A single one left out is named, not counted ("zlib-1.3.2 144 KiB"). (A grey box drawn to scale was
tried: a huge empty slab on big sets, an unlabelled sliver on small
ones.) So boxes are to scale with each other, and the line says what they
leave out. Several box shapes are tried and the one that names the most
wins. A selected box too small to carry its name and size
gets a floating label with a lens (⌕): the map never moves or rescales
under the cursor. Drawn in half-rows. The selected one's size, on that
line or its label, says what it is where it fits: "⌕ nix-2.35.4  7.5 KiB
its own files" (2026-12-18: the bare size beside a list's "takes up
126 MiB" and the inspector's "frees 651 KiB" read as a third answer to
one question).

| Zone | Job | Rules |
|---|---|---|
| ① Header | the pages, and the headline: how big, how much garbage | one line; the headline is left out on home, which says it better; what doesn't fit goes, least important first; unreadable roots and running as root always show: in a narrow window the name and the other pages' names go first, then the error, then the words ("▲ numbers wrong", "▲ root") |
| ② Trek trail | where you are and how you got here | Esc walks back one step |
| ③ Main list | the view's rows | every number labelled; bundles named "biggest + N paths" |
| ④ Inspector | full card for the selection | same card layout everywhere; a card about a store path (a path, a package's main path, a root's target, a change that has one) has its full `/nix/store/<hash>-<name>` under its heading, muted and whole, wrapped when narrow and never cut: it tells two of one name apart, so the lists don't have to (2026-12-18); hidden under 96 columns, `i` shows it; a root's card says first whether it can go; cut short, its frame says "more below: shift ↓ or J" (help, cut short, says "more below: ↓": one wording) (it never ends on a bare heading or gap: the gap nearest the cut goes and the next line comes in), and shift ↑↓ (PgUp/PgDn) or J/K scroll it while ↑↓ keep moving the list (some terminals keep shift PgUp/PgDn, and the Linux console shift ↑↓, for themselves); only while it's on screen; another row starts at its top (a trial, 2026-12-12: kept if it doesn't get in the way) |
| ⑤ Keys | the keys valid *here*: only those that work on the selected row (no `w` on a bucket, no `f` on a path no root points at) | sheds the least important keys when narrow; help and quit stay |

**The command menu (`c`).** Instead of a strip that shows one command cut
off mid-path, `c` opens a menu of every command relevant where you are,
in three groups, with the highlighted one explained underneath:

```
╭ the Nix commands ─────────────────────────────────────────────────────╮
│ for lolcat-100.0.1 (selected)                                         │
│ ❯ size    nix path-info -Sh /nix/store/sfg6…-lolcat-100.0.1           │
│   why     nix why-depends /nix/store/c1fb…-lolcat-… /nix/store/sfg6…  │
│   needs   nix-store --query --references /nix/store/sfg6…-lolcat-…    │
│   roots   nix-store --query --roots /nix/store/sfg6…-lolcat-100.0.1   │
│                                                                       │
│ for this page                                                         │
│   page    nix-store --query --references /nix/store/c1fb…-lolcat-…    │
│                                                                       │
│ the same answer from nix-trek                                         │
│   script  nix-trek why /nix/store/sfg6…-lolcat-100.0.1                │
│   script  nix-trek needs /nix/store/c1fb…-lolcat-100.0.1              │
│ ───────────────────────────────────────────────────────────────────── │
│ $ nix path-info -Sh /nix/store/sfg6xslixkmn30vw4208diw39jm1h6si-lol…  │
│ Shows the size of this path together with everything it needs …       │
│   path-info  show information about store paths   (…its parts)        │
│ ✓ only reads; changes nothing                                         │
│ compared with nix-trek: …                                             │
│                                 ↑↓ choose   ⏎ copy   c esc close        │
╰───────────────────────────────────────────────────────────────────────╯
```

- **For the selection:** why (`nix why-depends` from the root the why
  view's route starts at; see below for routes through a recipe), needs
  (`--references`), size (`path-info -Sh`), roots (`--query --roots`).
  The first is what `c` used to copy, so `c ⏎` copies it in two keys.
- **For this page:** the command behind the list itself, whatever is
  selected (the needs page's `--references`, the why page's
  `why-depends`, the overview's pipeline).
- **The same answer from nix-trek:** `nix-trek why …` (`why --all …` on
  a why page showing every route), `closure …`, `roots`, `status`, each
  with `--json` explained: the scriptable form.
- **A setting's value** (Config): `nix eval` of it in your config, as a
  rebuild reads it. A package or a list of them is printed by name
  (`--apply 'map (p: p.name or p)'`): bare, Nix prints each package's
  recipe path, which says nothing to anyone (2026-12-12).
- Each command appears once. In the list, store hashes shrink to four
  characters so names tell paths apart; the details show it in full.

The command is never cut off in the details. On the cleanup page it lists every
step's command.

**Narrow terminals:** under 96 columns the Inspector takes the map's place
when you press `i`. Under ~70, the pulse bar shrinks to one line. It never
truncates numbers, only names (from the middle: `python3-…-3.12.8`).

---

## 7. Views

### The pages (decided 2026-12-10)

The line: **explain what is on this machine**, not wrap every Nix command.
Each page answers a question a newcomer would ask out loud:

| Page | Question | State |
|---|---|---|
| **Home** | how is my system doing? | built: its "status" in plain sentences, and a panel for each tab: generations as bars, the map, biggest paths, installed as counts, what the config brings. An aggregate, not a menu of the other pages |
| **Installed** | what do I have, and did I ask for it? | built: your system config, your profile, what came with NixOS, other users (see below) |
| **Generations** | what can I go back to, and what changed? | built: each generation says what it changed from the one before, in packages; `d` compares any two |
| **Space** | what's taking up room, and what can go? | built: the breakdown, with cleaning up, the roots and the sharing map one step in |
| **Config** | what did I ask for, and where? | built, NixOS only: what each file of your config sets, in the order it's written (see "The config page") |

What a path needs, what building it takes and why it's here are questions
about *one thing*, so they are keys that work everywhere, not pages. Roots
aren't a page either: nobody new asks "what are my roots?". They are the
explanation of why something is kept, so Space leads to them.

**Esc** goes back inside a page and stops at its start.

### Installed: who asked for it (decided 2026-12-10)

What is installed comes from the store. *Who asked* is only in the config,
so Nix evaluates it (`trek-core/src/origins.nix`) and reports, for every
definition of `environment.systemPackages`, the file it is in.

| Group | What | "Comes from" |
|---|---|---|
| in your config, not applied yet | asked for, not in the running system: the system's packages and what it gives users | file or setting |
| your system config | listed in your files, or brought by a setting you turned on | `configuration.nix` / `programs.firefox.enable`; a module without a file handed to `nixosSystem` is `flake.nix` only when flake.nix names the package, else `your config` (a helper like `mkHost` or `import ./x.nix` wrote it elsewhere) |
| your profile | `nix profile` | what was typed: `nixpkgs#jq` |
| yours, from the system config | `users.users.<you>.packages`; shown without evaluating | the file, once the config is read (not when it's written in an `mkIf` or the like) |
| from modules you import | a module that is neither yours nor NixOS's adds it, or turns on the NixOS module that does (unless you turned that module on) | its file, after the flake input it's from: `ext/nix/extmod.nix` |
| running, but not in your config now | taken out, not applied yet | |
| came with NixOS | the rest | the part of NixOS that adds it |
| other users' | last | |

- **A setting you turned on counts as asking.** `programs.git.enable = true`
  makes NixOS's own file add git. So for each module that adds packages we
  look for its `enable` option (of several, the one with the shortest name;
  of two as short, one somebody set) and who set it. If that was another
  module, who turned that one on (printing brings colord), unless it's on
  everywhere: by default, or by a module without a switch. A module without
  an `enable` goes by any switch of its own that you set (fzf). A feature
  can also be spread over several modules with the switch in only one (the
  firewall; wireplumber, which is on by default when PipeWire is). So a
  module that nobody turned on goes by the folder all its own options are
  in, and the nearest `enable` there that somebody set. An option's default
  isn't somebody: NixOS lists it as set by the file that declares it. Nor is
  a rename: a module turned on by the old name of its switch
  (`services.xserver.desktopManager.gnome.enable`) has the new one set by
  the file that renamed it, so a hidden `enable` of the module's that you
  set (old names aren't in the manual) counts. What a package brings along
  (its manual, what its `propagated-user-env-packages` lists) is whose the
  package is. Only options with a value (set, or a default) are looked at:
  an old name for another option (Redis's, Grafana's) aborts when asked for
  its value.
- **"Takes up"** is a package with what only it needs, of all the system has
  (dominators from the system): what you'd be rid of without it. Its own
  size misled: firefox is a 1.5 MiB wrapper around 650.
- **A specialisation running** (the current generation's
  `specialisation/<name>` is `/run/current-system`) is what Installed
  compares: its `system-path`, and the packages it adds, which count as
  asked for by `specialisation.<name>` in the file that makes it (only its
  config can be read, not who set what in it). A rebuild preview does
  too (2026-12-17): it reads `specialisation.<name>.configuration`, as
  NixOS builds that specialisation's system, so it says when the config
  is what is running rather than listing all the specialisation adds as
  going, and the switch command it shows carries `--specialisation
  <name>`, so it applies what was previewed rather than the base. An
  update compares the config with itself, so it reads the base.
- **It proves itself.** The evaluation also gives the `system-path`; when
  that is the running one, and each user has all the packages the config
  lists for them, the answer is about exactly this system. Only then is
  anything remembered (`~/.cache/nix-trek`, never as root), and a store
  path never changes, so it stays true. When the `system-path` isn't the
  running one, the two groups about unapplied changes appear. Users'
  packages aren't in it, so theirs are compared on their own: one the
  config lists that a user doesn't have is "not applied yet" either way.
- **Read-only.** Nothing is built: `--readonly-mode`, no build jobs and
  no remote builders, no substitutes. Import from derivation (Stylix's
  themes) reads what is built already; what would need building first
  says so, and that `nixos-rebuild dry-build` builds it. A config is read
  when the page opens (1.6 s on the dev VM), and again on `r`. A flake
  too (2026-12-12): it used to wait for Enter, because Nix copies its
  files into the store to read it (one path, even with `--read-only`), as
  a rebuild does; but a button to press first was easy to miss, and the
  copy is garbage a cleanup takes. An answer remembered from before
  offers "read your config again".
- **A flake is handed over as a rebuild hands it**: by its folder, so Nix
  finds the Git repo it's in and copies only what Git knows. Ignored
  secrets and `.git` stay out of the store, a flake in a folder of its repo
  can import files beside it, and `self.rev` works. What needs the flake
  itself (its inputs, where its files are) takes `builtins.getFlake` of the
  folder *as Nix resolves it* (`nix flake metadata`, `flake.rs`), never of
  a bare folder, which would copy everything in it. Files are named from
  the folder Nix copies: the top of the repo. `/etc/nixos/flake.nix` can
  be a link to a flake elsewhere, as `nixos-rebuild` allows; then it's that
  flake's folder. A folder given without a flake.nix is looked above, as
  Nix does (up to the top of its Git repo, the edge of its disk or `/`;
  `?dir=` then goes down from there), and flake.lock is read beside the
  flake.nix found; with none, nix-trek says so before Nix copies anything
  (`flake::folder`).
- **Offline first, then what it needs** (2026-12-12). Every read of your
  config (Config, Installed, the rebuild preview and an update's "now") is
  tried offline first: `--offline` alone still lets Nix fetch what isn't
  here, so it also gets proxies on a closed port and Git only local repos.
  That's quick, and nothing is fetched that's already here. A read that
  failed only for something not on this machine yet is read again at once,
  by itself, letting Nix download it, as a rebuild would: asking first was
  only a button to press for what Nix does anyway. A flake's missing inputs
  are fetched by `nix flake archive`, which reads only the lock file, and
  the read stays offline: it is impure, and an impure read with the
  network open could send what it reads anywhere. What a flake fetches
  while it's read (a `fetchTarball`, not an input) isn't fetched: the
  message says `nixos-rebuild dry-build` gets it. A config of channels is
  read again with the network, as `nixos-rebuild` reads it. Either way
  nothing is refreshed that was fetched before, and nothing asks on the
  terminal (no Git or ssh prompt); the lock file stays as it was
  (`--no-write-lock-file`). With no network, it fails at once and says
  what it needed.
- **What reading makes goes in the store, when it must** (2026-12-12).
  Reads are `--read-only`: evaluating without it writes every recipe it
  looks at, thousands of small files. But some flakes (snowfall-lib) read a
  second copy of their folder, which Nix has to put in the store first:
  after an edit, a read-only read fails. Then it's read again letting Nix
  write (`Allow::writes`), as a rebuild would anyway; what it puts there is
  garbage a cleanup takes. Reads try in order: as they are, then with
  downloads, then writing, each only if the last failed for want of it
  (`Allow::step_by_step`).
- **Your config's repo is trusted, whoever owns it** (2026-12-12). Git
  won't let Nix read a repo somebody else owns (a root-owned /etc/nixos,
  read as you), because its settings could run commands as you. But this
  is the repo your system is built from: whoever owns it already decides
  what runs at the next rebuild. So reads of a flake in such a repo trust
  it, that one repo and only for nix-trek's own commands
  (`flake::trust_repo`): Nix's Git heeds only settings files, so the
  command gets a settings folder of its own in nix-trek's cache, with your
  Git settings included and Nix's own folder linked to yours. Your
  settings are never changed.
- **Errors say what to do** for the usual ones (`installed::explain`): a
  file Git doesn't know (`git add`, or, if Git ignores it, that it does), a
  repo that isn't yours (`safe.directory`), a file Nix can't copy from a
  folder outside Git.
- **If it can't be read**, the system stays one group and Nix's error is at
  the top of the page, also when an earlier answer is still shown. Never a
  guess. If only the settings can't be (looking at them
  walks every option, and one can break), the files still say who listed
  what; the page says why the rest counts as NixOS's, and that answer isn't
  remembered.
- Home's "installed" uses the same groups once they are known.
- The `flake` setting (`--flake`, `NIX_TREK_FLAKE`) says where the config is
  when it isn't in /etc/nixos. A machine named there (`folder#name`) must
  be in the flake, as for a rebuild; without a name it's the host's, and a
  flake with only one machine means that one.
- An install-day `/etc/nixos/configuration.nix` isn't taken for the config
  when the running system was built from a flake (its version has the day
  of its nixpkgs in it, `25.11.20261119.abc1234`, where a channel's has a
  count). Then, as with no config at all, the Config and Installed pages
  and the CLI say so and show how to name one: `nix-trek --flake ~/nixos`,
  or the `flake` setting in config.toml (help says it too). Never a rebuild command for a file the system
  isn't made from.
- Not yet: nix-darwin and standalone Home Manager configs (their packages
  show, not who asked), and the line in the file.

### Cleaning up (built 2026-12-10)

`x` anywhere, or from home's status and Space. Enter or space ticks.

| What | How |
|---|---|
| the garbage: what nothing needs | always goes |
| an older generation | goes if you tick it: one by one, by group, or `a` all older; with `--older-than 30d`, those made over 30 days ago but the one in use then |
| a generation newer than the one in use (you went back) | only by hand, one by one |
| the one in use, the one that starts next, the one running, the one booted (or one of its specialisations) | never, labelled as on Generations; Nix itself only protects the profile's |
| the links your builds and dev shells left (`result`, `.direnv`) | go if you tick them, or with `--links` |
| other people's profiles, or any whose current generation can't be seen | not listed |

`nix-trek cleanup` without `--older-than` says how many older generations
could go too, and the flag that takes them: `--older-than 30d` only when
one may be that old, else `0d` (2026-12-18: on a week-old machine it
offered a 30 days that would take nothing).

- **Sizes go on groups of generations** (2026-12-11), not on each one. It
  first said what each frees alone, which was true and misleading: on a
  real laptop seven rows added up to 420 MiB and freed 12.5 GiB together,
  because old generations mostly share with each other. A running total
  ("with all older ones") misled too: a tick box is about its own row. So
  generations from the same nixpkgs (its date is in the system's name) are a
  group, with a tick of its own and what it frees if all of it goes. Enter
  on it ticks them all. A generation's own "frees alone" is in the
  inspector. The profile's heading, here and on Generations, says what all
  its old ones free. A third way was weighed and left out (2026-12-14):
  what a row adds to what's ticked ("+6 MiB if it goes too"). True, but it
  jumps with the order you tick: the first says almost nothing, the last
  of a group frees what they all shared. The button's total already moves.
- **A cleanup row says what deleting it loses** (2026-12-14), not what
  changed in it: "+ jq" beside a tick read as "this deletes jq", when the
  generation in use still has jq. Each row says "no packages lost", or "1
  package goes · 2 old versions go": what it has, at its version, that no
  generation left after the cleanup has (those ticked count as gone). The
  inspector lists them, "firefox 120 (you have 121)", or says no package is
  lost. Settings count too (2026-12-14): each service and
  file in /etc, by what its link points at, that no generation left has as
  it is ("5 old settings go"; generation 1 in the VM had the old hostname).
  Only when neither packages nor settings go does a row say "nothing
  lost". The inspector lists both, and `nix-trek cleanup` says it for
  each generation it deletes (`loses` in its JSON). One engine function
  (`cleanup::Losses`) serves both. A group's row sums up its members,
  whole or not at all. Read from links, once per generation: quick. The
  generations page keeps "+ jq": there it's history, not a consequence.
  A user profile has no services or /etc, so its "nothing lost" speaks
  only of packages (`settings_compared` in the JSON says which).
- **Words a review tripped on** (2026-12-14). A profile's heading says
  "the 4 that can go: … together · 2 is booted, kept" when an older one
  stays, not "all 4 old ones" beside five. Home's "8 older generations"
  says how many in each profile. The group built from the nixpkgs in use
  is "same versions as now". Projects "can be built again", not "easily":
  a whole system build isn't quick. A project with one link is named by
  the link (`~/update-unstable`), not its folder (`~`).
- **What an update takes for good, worked out path by path**
  (2026-12-17). The unstable preview in the VM said "after cleanup: about
  1.3 GiB more than now" over "in all: 1.1 GiB → 1.1 GiB (-43.2 MiB)",
  which read as a contradiction. Two things were wrong. "In all" was the
  system's size, not the store's growth, and what this machine builds
  (its initrd, kernel modules, /etc) counted 0. And "after cleanup" was
  the download unpacked, less old versions matched by name that only
  system generations keep: it counted what is only needed for the
  update, which a cleanup deletes, and said nothing of the 834 MiB of old
  versions that bench, `~/trek-roots` and dev shells keep. Now, when the
  preview has the new system whole (`cost::whole`), it is worked out
  path by path: the new system's paths not here yet, less the running
  system's it drops that only system generations keep; those other roots
  keep stay, and an "old versions" line says how much and which kinds
  keep them ("834 MiB stay (profiles, builds, dev shells)";
  `old_kept_bytes`, `old_kept_by`). What is built here counts as big as
  the same thing in the running system. The size line is "size with all
  it needs" (a fact row in the app, with a card saying it isn't the
  growth); what is built here with nothing like it running has no size
  until it's built, so the line says "not counting some of what's built
  here" (`unsized_built`: mostly small files NixOS writes, so no count,
  which would alarm; but from a channel, nixpkgs' own source, 226 MiB).
  Measured against the store, building that unstable system in the VM:
  it grows by 954 MiB after a cleanup; the old way said 1.3 GiB, this
  says 824 MiB; the system grows 129 MiB, which said −43 MiB and now
  says −8 MiB, not counting that source.
- **A profile it won't empty says how to remove it** (2026-12-17). The
  cleanup's card said "the current generation can't be deleted" of any
  profile, read as "impossible", though a profile of your own (`bench`,
  made with `nix-env -p … --set`) can be removed: it's two links. nix-trek
  still never deletes the generation in use, but for a profile of yours
  that isn't your default one, Home Manager's, channels or the system, it
  says "nix-trek won't delete the generation in use: that removes the
  whole profile. If nothing uses it any more, c shows how", and `c`, the
  CLI's cleanup text and the JSON (`profiles[].remove_by_hand`) give the
  command: Nix's own `nix profile wipe-history --profile …`, then `rm`
  of the profile's link and its current generation's, each named, never
  a glob (`bench-*-link` would take what you may want to keep). Nix has
  no command that removes a profile. Other roots at the same path are
  named, as what it keeps stays while they point at it. It can't know
  whether a script, a service or your PATH uses a profile, so it never
  runs this itself, and the system, your default profile and Home
  Manager's get no command: removing those uninstalls what you use.
- **Links, not projects** (2026-12-16). The cleanup listed these as
  "your projects" ("~/x · 3 builds"), and `--projects` let go of them:
  read as ticking the folder, as if it and whatever else is in it would
  go, though only links ever do. The heading is now "links your builds
  left", a row counts and names the links it removes ("~/x · 2 build
  links: result, result-man"), not the builds they came from, the card
  says the folder and your files stay, and the flag is `--links` (renamed
  outright: no release had it). The JSON keeps `projects[]`, each a
  folder and its `links`: no field changes, so no schema bump.
- **Nothing is deleted before you have seen it**: the map shows what would
  go, and the question shows every command. `y` is yes; Enter isn't, since
  Enter opened it.
- **Projects** (2026-12-11): a `result` link, or direnv's, keeps all it
  points at, and is soon forgotten. So does a link a build was told to make
  by another name (`-o image.tar.gz`): any link into the store in your home,
  outside hidden folders (where tools such as Home Manager keep theirs),
  counts as a build result of its folder. A profile `nix develop
  --profile ./dev` made is a dev shell, not a profile of packages: its
  generations point at one file (`…-env`), never a folder, and it isn't
  where profiles are kept. Its generations' links go; `dev` itself, a
  link to them rather than into the store, stays, pointing at nothing.
  Ticking a folder's row removes its
  links with `rm`, and nothing else of its: only symbolic links into the
  store, in folders you own, looked at again just before. Any that has
  become something else stops the step before it starts. It's the first
  step, so that going wrong costs nothing.
- **/boot** (2026-12-11): with a boot partition of its own, home warns when
  a new kernel and its initrd (going by the ones there are) wouldn't fit
  one and a half times over. Deleting old generations is what makes room.
  With GRUB only /boot counts: its EFI partition holds no kernels. Which
  bootloader it is comes from the system's `switch-to-configuration`, which
  anyone can read.
- **The steps**, each one command: `nix-env --delete-generations` per
  profile, then on NixOS the boot menu, then `nix store gc`. Never `-d`,
  which deletes all but the current one, newer ones included.
- **The boot menu.** Nix doesn't touch it, so a deleted generation stays
  listed until the next rebuild and wouldn't boot (the NixOS manual,
  "NixOS Boot Entries"; `systemd-boot-builder.py` and `install-grub.pl`
  write the menu from the generations there are). So:
  `/nix/var/nix/profiles/system/bin/switch-to-configuration boot`, which
  doesn't rebuild, so it can't apply half-finished edits to your config.
  Skipped in a container, which has no menu. With GRUB (real boots in a VM,
  2026-12-12):
  - **It goes to disk before anything is deleted from the store.**
    `install-grub.pl` renames its new menu into place without flushing it;
    on a FAT /boot a power cut in the next ~30 s left the grub> prompt. A
    `sync` follows the step.
  - **The default stays what it was.** A specialisation's own
    `switch-to-configuration boot` makes it GRUB's default
    (`nixos-rebuild boot --specialisation`), the system's makes the plain
    one the default. So the menu is written by the one the first entry's
    `init=` names in /boot/grub/grub.cfg (past the `${next_entry}` line
    every menu has for `grub-reboot`), and the question says which it
    keeps. /boot/grub is usually root's alone; then what runs can't tell
    (picked once from the menu, or made the default, look the same), so
    nothing is guessed: the system's writes it, and the question says GRUB
    then starts the plain system by default. A menu a rebuild has written
    since a cleanup failed isn't written again.
  - **A full /boot names what to delete.** GRUB copies every generation's
    kernel before removing old ones, so after an update filled /boot the
    menu step fails every time. The failure, and Home's "nearly full"
    card, list the kernels and initrds in /boot/kernels that nothing the
    menu is made from starts with: generations of the system and of its
    own profiles (`--profile-name`), their specialisations, what runs and
    what was booted. Other files there (an initrd's `-secrets`, Xen) are
    never listed. The command is to copy; nix-trek doesn't run it.
  - A failed step says why: its first and last lines, without a Python
    traceback's frames.
  - While the menu may be behind, Home, the garbage card and the CLI say
    so: a gc by itself would leave entries that start nothing. Not once
    the menu's folder has changed since (a rebuild wrote it).
- **Any failure stops it.** The menu comes before the store, so if it
  can't be written, what it lists still boots. Until it is, the next cleanup tries
  it first, even with nothing else to do, however the last one ended: `~/.cache/nix-trek/boot-menu-behind`
  lists the system's generations a cleanup is about to delete, and counts
  once any of them has gone (not if you said no to sudo). Stopped
  while Nix is deleting, a path can be left half deleted: Nix drops it from
  its database before its files, so nothing can see it after. So
  `~/.cache/nix-trek/collecting` is there from the start of that step to
  its end, and while it is, a cleanup is offered to finish it, with
  nothing else to delete. Ctrl-c during one, in the app or on the command
  line, stops it as esc does: at once while Nix deletes from the store,
  else when the step under way has ended. The steps don't hear it
  themselves: one runs away from the terminal, or, when sudo may have to
  ask there for a password, ignoring it (sudo passes that on, and still
  lets ctrl-c answer the password). SIGTERM, or SIGINT from `kill`, does
  in the app what ctrl-c does, within two seconds, and gives the terminal
  back as it was. A terminal that goes away while SIGHUP is ignored
  (`nohup`) ends it the same way, rather than leaving it spinning on a
  full core. Ended before the boot menu is written,
  with generations of the system deleted, it says the menu still lists
  them and gives the command to write it now. Left from the app, what it
  did is said once the terminal is back, however it ended.
- **All of the question has to have been on screen** before `y` works.
  If the store changes under it so that it would run something else (a
  ticked generation is in use by now), it's asked again from the top.
- **`nix-trek cleanup` asks on the terminal**; `--yes` doesn't ask. With
  nobody to ask (a script, cron, `echo y |`) it deletes nothing and says so
  on stderr, or it would seem to have worked. Read in a pager, it's a look.
  It exits 1 when a step fails (a link `rm` can't remove, `nix-env` or
  Nix's gc failing, the boot menu) or is stopped, saying what was done
  before; 0 when it ran to the end, had nothing to do, or deleted nothing
  because nobody said yes.
- **Profiles are told apart by path**, never by name: "your profile" can be
  both `~/.local/state/nix/profiles/profile` and an older one under
  `/nix/var/nix/profiles/per-user`.
- Not offered: systems under names of their own (`nixos-rebuild -p`). While
  one of those runs, the system's own aren't either, and the boot menu
  isn't written: writing it from `system` would make that the one to start.
- **sudo** only for the steps that need it. The app steps aside and sudo
  itself asks on the plain terminal, so nix-trek never sees the password.
  Wrong three times, or ctrl-c: back to the question, nothing deleted.
- **Progress is real**: Nix prints each path as it goes, and nix-trek knows
  its size. Boxes leave the map as their paths do, over a progress bar that
  names what just went. Esc stops it.
- **It reads downwards**: the garbage, the old generations you could tick,
  and the button with the total, which stays in view however long the list
  is. (It first had the button on top, before anything said what it did.)
- **"source" says what it is** (2026-12-12). Nix calls every flake input
  and every folder a flake was read from "source", so the map was a wall
  of boxes of that name. At load, each one is named by what's at its top
  (`store::what_folder_is`), as "nix-trek (source)": its flake.nix's
  description, up to a colon (read from its first 4 KB: see "What anyone
  made is read with care", section 14); else the name in its Cargo.toml,
  pyproject.toml or package.json; else its first few entries. nixpkgs
  keeps its own name (`nixpkgs-25.11`). A directory listing and a small
  file each: the store still loads in milliseconds. The inspector of any
  path put in the store as plain files, not built (a "source", a download,
  a config file's folder), lists the biggest things inside, worked out in
  the background the first time it's selected (a build folder copied by
  mistake shows as `target/ 9.9 GiB`). A built package doesn't: its
  `lib/` and `bin/` say little, and its name says what it is. Its "what
  it is" says "the recipes for every package" only for nixpkgs; other
  renamed folders are "a folder Nix copied into the store to build from:
  a flake you built or ran, or one of its inputs".
- **Lookalikes in a short list** (2026-12-18). The inspector's
  "biggest" (cleanup's garbage, the shared space, a group) listed "9.7
  GiB nix-trek (source)" three times with nothing to tell them apart. It
  now gives a name that another row of it shares the start of its hash,
  as home's panel does, and when one is a "(source)", a line under the list
  says what that is (`store::source_note`); so does the CLI's `paths`.
- **A package's parts, listed** (2026-12-13). nixpkgs splits many
  packages into outputs, one store path each from one build: sqlite is
  `-bin` (its commands), `-doc`, `-man`, and its library. "All its parts:
  36.9 MiB (3 paths)" left you asking which, and the same path opened from
  Home said nothing of the others. Now any path that is one output of an
  installed package lists them all, biggest first, in plain words ("doc
  its documentation 34.9 MiB"), marking "← details below", the one the card's
  numbers are about. The output's name is what its store name adds to
  the rest's ("-bin"); the one adding nothing is "out". On Installed the
  card is titled as its row, "sqlite 3.50.4"; elsewhere it's the path's
  own name, with "part of sqlite 3.50.4".
- **A wrapper is the package it wraps** (2026-12-12). Configs often list
  a wrapper they make around an app (`symlinkJoin` + `wrapProgram`, as in
  a `useLibsecret` helper): `vscodium-libsecret` around `vscodium`. On
  Installed a wrapper without a version takes the version of the package
  whose name its own begins with, and its card says what it wraps; that
  package's card says it's inside the wrapper, and where the wrapper is
  listed, when the wrapper is its only user. The update preview names
  wrappers the same way.
- **"Garbage"**, one word everywhere, JSON included: it's what Nix people
  call it. "Unused" would be wrong, since old generations are unused and
  not garbage.
- A project's links are offered only in a folder of yours that nobody else
  can change: no linked folder on the way, every folder above yours or
  root's, none writable by others unless sticky like /tmp. Otherwise another
  user could make a link of yours look like theirs. A link of yours in a
  sticky folder (`result` in /tmp, root's) is offered too (2026-12-12):
  there only its owner can rename or remove it. Checked again just
  before `rm`. One left out says it's in a folder nix-trek can't be sure
  only you can change, which covers a linked folder of your own too.
- Pasted text is text, never keys: a `y` in a paste mustn't answer the
  question. Ctrl or alt with a letter does nothing but ctrl-c. "Copy the
  commands" joins them with `&&`, so a paste stops at the first that fails.

### Filter and sort (2026-12-11)

`/` filters the list on screen as you type, as it does in most terminal
programs; `s` searches everything. It looks at what a row says and where it
comes from: a package's file or setting, a generation's changes. All the words
have to match. Rows stay under their headings, and those with nothing left go;
a heading says how many under it match, before what it says of them all.
Nothing found: Enter searches everything for the same words; on Config,
which lists only what you set, it also gives search.nixos.org's address
for those words, where every setting is. Esc clears it.

- Not on Clean up: what is ticked out of sight would still be deleted. Not
  on home or Space, which are short.
- `/` only ever filters, and `s` only ever searches (on the search page,
  `s` changes the search). Where nothing filters, `/` says so and points at
  `s` (2026-12-14): it used to search there instead, so the same key did two
  things depending on the page, and reviewers lost track of which.
- `o` sorts: Installed by name, size or where it comes from; roots by what
  they free, size with deps or name; what a path needs by what only it
  brings in, size with deps or name; other lists of paths by size or name. Not
  Generations (by date) or Config (as written): their order means something.
  The cursor stays on the row it was on, wherever the new order puts it.
- A list cut short at 500 rows is filtered and sorted whole.
- No categories ("browsers"): Nix has none to go by.
- The line being typed takes the place of the column titles; once it's typed
  the filter moves beside the page's name.
- On Installed, Generations and Config the heading above stays on top.
- **Keys**: the bar shows ten at most, `?` the rest. A key means one thing.
  Pressed where it does nothing, a key says where it would (`/`, `a`, `o`,
  `e`, `u`, `m`, space, `J K`): never nothing at all.
  `d` by date is gone (groups do it), and so is `s` for sudo: naming hidden
  programs is rare, so it's a line in the list of roots. Only on Linux: on
  macOS Nix doesn't name them even to root, so there is no line, and help
  says they can't be named there.

### What hidden roots are (2026-12-11)

Without sudo Nix says `{censored}` for whatever a program uses: libraries
too, and while Nix builds or evaluates, thousands of recipes. So they're
"in use by running programs", never a number of programs, and in the list of roots they
fold into one line, before the list is cut short at 500, or they could push
yours off its end unsaid. Sorting keeps them folded; only a filter looks
through them. The menu of commands pins what the selected one does:
on a small screen the list scrolls, the warnings don't go.

### Finding packages (built 2026-12-10)

`s` is one search over two places: what is in the store, then all of
nixpkgs. You shouldn't have to know whether you have something before you
can look for it. The store's results are all listed when there are nine
or fewer, recipes last; past that, eight and "→ show them all" (one
result and "show them all 7" over a blank list, 2026-12-18, broke
"nothing blank").

- **A list is downloaded, once you say so.** Nothing on a machine can
  answer "which package has `pg_isready`?": the recipes (nixpkgs' source)
  may be there, but reading them all took 43 s, and no recipe says which
  commands come out. So: `packages.json.br` of the channel (names, what
  they're for; 9–11 MB) and nix-index-database's small index (commands;
  2 MB). Fetched with `curl`, so nix-trek has no network code.
- **Boiled down**: 422 MB unpacked becomes a 13 MB file in
  `~/.cache/nix-trek`, a line per package. Getting it took 5.4 s in all,
  with a peak of 113 MB while unpacking; a search takes 0.1 s and never
  more than 30 MB (Mac, 152,677 packages).
- **Which nixpkgs**: `nixos-<version>` on NixOS, else `nixpkgs-unstable`,
  so versions match what `nixpkgs#…` means there. A version with no
  channel yet (the server says there's no such list: 404, 403 or 410)
  takes `nixos-unstable`'s. Any other answer is an error, and the list you
  have stays.
- **Staying fresh**: the search says how old its list is: in the heading,
  or, once it offers a newer one, beside that row, where it fits at any
  size. After a week it offers a newer one; `u` gets it any time, and
  the first one too, with the progress on that row as if it had been
  chosen (one download at a time). The server is asked when its
  lists changed first, so nothing is downloaded twice. Never by itself.
  When GitHub can't be reached for the commands, the last list's are
  kept (and it says so, above the row that tries again), rather than
  losing them; the next update asks for them again.
- **Ranking**: its name, its main command, any command, a prefix, part of
  a name, then what it's for. Libraries inside sets (`python3Packages.…`)
  and packages for other machines come later. A version after a name
  (`ripgrep 15`, or `ripgrep-15.1.0` as the store spells it) keeps the
  packages at that version; a version alone is not a name. Names are
  taken as people write them: `pkgs.x` and `nixpkgs#x` are `x`, and
  `python3Packages.x`, which the list never names (it has a set per
  Python version), is in the set of the list's own python3; of two alike,
  that set comes first.
- **What you have**: a package is marked "in your store" when something
  keeps that name at that version: the package, not only its manual or
  libraries. Another build of the same name and version (`curlFull`
  beside `curl`) can't be told apart in the list: the mark says what is
  in the store, not that this very one is installed. The details say
  "your store has 2.35.4, not this version", or "not installed here".
  The mark and its `●` are in the state's colour, as a path's are: green
  when one kind of root keeps that version, yellow when two or more do
  (shared). Until 2026-12-18 they were always green; the engine now
  carries the kinds (`kept_by` in `find --json`), and the CLI's
  "(in your store)" takes the same colour.
- **nix-trek doesn't install.** Enter or `c` on a package lists the ways,
  ready to copy: run it once, a shell, your profile, a line for NixOS,
  nix-darwin or Home Manager. What "run it" runs: the command looked for,
  else the main one, else the one called like the package, else the only
  one; a package with several and none of those has nothing to run. One
  Nix would refuse (broken, insecure, made for other machines) says so on
  its row, where "in your store" goes, and above its commands. They suit the machine: older commands
  without flakes, the extra words for non-free software.
- **Limits**: the index leaves out packages Nix's public server doesn't
  have, mostly non-free ones (their names are still found), and describes
  unstable, so on a stable NixOS a few commands may be missing or extra.
- **Messages** (the box near the bottom: "copied", "sorted by size", "f
  works on a root…") last 2.5 s or until the next key, whichever comes
  first (2026-12-14), so one never sits over what you've moved on to.
- **Panel titles** (2026-12-14): home's panels name the key that opens
  their page in brackets, `[3] generations`, so "4 your Nix store" no
  longer reads as a count. A title too long for its frame is cut at a
  word ("installed packages, without…"); only where that would lose most
  of it (a long store name) is it cut in the middle, keeping both ends.
- Copies of nixpkgs in the store are named `nixpkgs-25.11` rather than
  Nix's `source` or `nixos-25.11…`; the inspector gives the real name.

**Help (`?`)** starts with one line: what nix-trek is, and that `x`
cleans up (2026-12-18: it also said looking deletes nothing, that it never
switches your system, and to start on home; the user found it too long.
Help is short, high-impact wording, not prose). Then the page: what it shows and every key it has, then
questions a newcomer would have ("What's a root?"), closed until opened.
Answers use this machine's own numbers ("You have 118"). A page whose
words need a question answers it: where details count recipes ("frees
alone … 1 recipe": home, space, cleanup), "What's a recipe (.drv)?" says
it is Nix's derivation, a build's instructions (2026-12-18). Symbols, every
key, and what nix-trek can't see come last.

- **One table of keys per page** (`tui/keys.rs`, 2026-12-14) feeds both the
  key bar and help, so they can't disagree. Each key has a word or two for
  the bar and a line for help, and says whether it works on the selected
  row: the bar shows only those, as many as fit (the least used go first);
  help lists every key the page has, also those for other rows ("on a root
  or a generation") and those the bar had no room for. Reviewers found
  keys that worked but neither the bar nor help named (`m` at 100x30, `f`
  on installed).
- **Your profile, when there's none** (2026-12-18). On a Mac before you
  install anything, `~/.nix-profile` points to
  `~/.local/state/nix/profiles/profile`, which isn't there: installed and
  generations showed only root's profile (where the installer put Nix),
  and yours vanished without a word. The engine notices a link that leads
  nowhere (`installed::no_profile`; it only reads the link) and both
  pages end with "your profile  none yet" and why; so do `installed`'s
  text, a `no_profile` piped line and `no_profile` in its JSON.
- **Only the width cuts the bar** (2026-12-18). A cap of ten keys hid `s`
  on generations, and `d` and `o` on installed (and `s` once something
  was marked), even at 320 columns. Now the widest bar has every key that
  works on the row (a test holds it to that); narrower, `i` and `m` go
  first (the panels on screen say they're there), then `d` off
  generations, sorting, search, why, the commands, the filter.

The sections below are the original sketches, kept for the parts still to
come.

Five views for the MVP. Rebuild isn't one: it is not part of the one
question.

### The config page (2026-12-11)

> *"What did I ask for, and where?"*

Tab 5, on NixOS only (elsewhere there is no tab 5, its key or its help):
what each file of a NixOS config sets, in the order it's written. The
file itself is on the right, at that line, and below it what the setting is
normally, who else sets it and what NixOS says it's for. It explains a
config; it never edits one (`c` has the command).

- **How:** NixOS merges every file into one set of options and forgets what
  came from where. So `config.nix` asks NixOS which files make up the config
  (`graph`, less those in `disabledModules`), then reads each of *yours*
  again the way NixOS does, with the same arguments, and walks what it
  returns. That gives names, lines, and which `mkIf` don't hold. 0.8 s.
- **Only yours.** Looking at all of NixOS's options fails on options a
  machine doesn't use: some stop Nix outright, which can't be caught.
- **With a flake**, as with any config, it's read when the page opens. Some flake libraries (snowfall-lib) read a second copy, named
  after the first (`<hash>-<its name>`): its files are yours too, here and
  on Installed, by their names in your folder.
- **Modules without a file**, written straight into flake.nix or an
  `imports`, are known to NixOS only as "unknown file". Those in flake.nix
  are caught by running it once more with a `nixosSystem` that does nothing
  but return what it was given; where each was written says whether it's
  yours. When that fails (a flake that builds its machines some other way)
  the page says what's missing. Somebody else's wrapper around a module
  (`importApply`, flake-parts' `flake.modules`) is looked into for yours,
  when it's a set or a function that asks for nothing: one that asks for an
  argument it isn't given stops Nix in a way that can't be caught. Where
  Nix names no file for a setting (or nixpkgs' flake.nix, where it was
  handed over), "set by" names the file of yours read so that sets it; if
  none does and all of flake.nix was read, "an input of your flake"; if not
  all, flake.nix; without a flake, "a module without a file". An input's own
  files go by its name (`dep/p.nix`), and never by how they were brought in
  (", via option …").
- **Home Manager** (2026-12-11), when it's part of a NixOS config: each
  person's modules are evaluated apart, and NixOS passes that on
  (`valueMeta`, since 25.11), so they're read just like NixOS's own. Its
  options share names with NixOS's, so they're kept under
  `home-manager.users.<name>.`. On its own (`~/.config/home-manager`) it
  isn't read; the page says so.
- **Settings that seem to do nothing** come first, under "worth a look":
  inside an `if` that isn't true; overruled, when the file isn't among those
  NixOS still lists for the option once the louder ones have won
  (`mkForce`, `mkDefault`), or when the line insists less than the winners
  do (`highestPrio`: so too in flake.nix, or a module brought in with
  `import`, whose file Nix doesn't know); or under a switch that is off
  (`services.nginx.virtualHosts` without `services.nginx.enable`), which is
  only *probably* nothing, since a few options are used without it (so
  `xdg.enable` and others that broad don't count). A
  setting that is what it would be anyway says "already the default"
  ("default" where a row is short; it said "as normal" until 2026-12-17,
  which read as nothing), a package too
  (the very same one, unless the default depends on other settings). Nix
  compares the line's own value with the default, not their text (two lists
  of sets can read alike). Never `system.stateVersion`: that has to stay.
  Never a line that may beat another: an `mkForce`, or an option another of
  your lines sets too. Nix doesn't show what a line beats (a desktop's
  `mkDefault` of the opposite), so the card never says a line isn't needed:
  only that it's the default unless a module changes that.
- **What it's for** is NixOS's description of the setting itself: of a
  part of an option, the option's own option (`users.users.<name>.extraGroups`,
  from the type's `getSubOptions`). Where only the option is known (a
  freeform part), the card says the text is what the option is for.
- **"Also set in"** leaves out modules whose part comes to nothing (an empty
  list, an `if` that isn't true).
- **A flake's inputs** come from `flake.lock` alone, so they're there at
  once, without asking or Nix. Worth a look: a NixOS release past its end (a
  month and a year in its name say when), a nixpkgs over 60 days old, and
  several versions of one thing (looked for down to 64 inputs deep), with
  the `follows` line that would leave one. It says that `follows` isn't always better. Several of your own
  inputs alone (nixpkgs beside nixpkgs-unstable) are a choice, not a worry;
  the card names each of yours by its input.
- **When it can't be read**, Nix's last error says why, with the file and
  line when Nix places it in a file of yours (Installed's says so too). A
  place in nixpkgs isn't given: a line of the module system says nothing of
  where the mistake is. With no file to show (an error, a link), the
  details take the file's place too, so the error is read whole at any size.
  When only part can't, it asks for less: without Home Manager's part, then
  without what's written in flake.nix, then without what settings come to,
  and says which part isn't shown. Without what settings come to, "normally"
  is only NixOS's own text for it (`defaultText`): no default is worked
  out, as any one may need something built first, which stops Nix outright.
- It's read again by itself when one of the files is edited (or was while
  it was read). When it can't be read, the error stays, without the page
  jumping, until a reading works: it's read again when a file is edited, and
  every 10 s, as the mistake may be in a file it brings in that isn't known
  yet; or ten times as long as the failed reading took, so a config that
  takes long to read doesn't keep Nix at it while it's mended. An edit is
  told by a file's time changing, not by it being later than the clock: a
  file can carry a time still to come (unpacked, or made where the clock is
  ahead).
- **Kept between runs** (2026-12-12). Reading a config takes Nix seconds,
  every time nix-trek starts. What Nix printed for the last good reading is
  kept (`~/.cache/nix-trek/config-*.json`, readable by you only; never as
  root) and replayed through the same code when the page opens, marked
  "as it was 2 hours ago" while it's read again, which replaces it; each
  setting's card says so too. It's replayed with the files' text as it was
  read, so lines are Nix's. A setting an edit since may have changed is dim
  and says "edited since": by `rnix`, a file whose settings' own text
  changed marks those; one where anything else changed (a `let`, an `if`
  around them) marks all of its settings. Edits while the page is open
  count. If the reading now fails, the kept one stays, as of then, under
  the error. A reading is kept for one config, machine, specialisation,
  `NIXOS_CONFIG`, `NIX_PATH` and nix-trek, in a folder only you can write
  to. It is only ever shown as of when it was read; the command line
  always reads now.
- **What the files say, at once** (2026-12-12). With nothing kept (the
  first time, or after a cache is cleared), the page opens on what the
  files write, read with `rnix` in a moment: from the file the config
  starts at, each file its `imports` (or a flake's `modules`) name by
  path, each setting with its value as written, all dim, under "as your
  files write it · Nix is reading it…". Nix's reading
  replaces it. Files brought in any other way, and what anything comes
  to, wait for Nix.
- Names that start the same, two or more in a row, share a heading
  (`services.locate` over `enable` and `package`). Three were the rule
  first, which left a pair looking like two unrelated lines.
- **Headings and long lists open and close** (2026-12-12). A heading over
  more than 5 settings starts closed, saying how many and their names
  ("▸ programs.zsh  6 settings: enable, enableCompletion, …"); 5 or fewer
  start open. A list of more than 5 things (`systemPackages`, mime types)
  starts closed with its count and first names; open, each is a row of its
  own, so a long list is read in the list that scrolls, not cut off in
  the inspector. Each lights up its own line in the file beside: Nix only
  says where a setting starts, so nix-trek reads the file's Nix itself
  (`rnix`, about 70 KB) to find each thing. When the list isn't written
  out as Nix has it (`++`, a function), the setting's line. ▸ / ▾ before a name says it opens. Enter or → opens or
  closes, ← closes or goes up to the heading, `e` opens all or closes
  all. A filter looks in everything, closed or not.

### No icicle (2026-12-14)

A path's needs were drawn for a while as an icicle (each dependency as
wide as what only it brings in). Taken out: the list beside it already
says the same in its "adds" column, a Nix closure is mostly shared so
the tree was one level and a grey "+28 smaller", and its slivers said less
than the treemap's named boxes. The needs page keeps the treemap.

### The CLI says what the app says (2026-12-14)

An audit found the commands behind the app; brought in step, all at once:
`shared` (now `together`) is "KEPT TOGETHER, BY WHICH ROOTS", every group, each coloured by
its state (green: one kind of root; yellow: several, as `status` counts
shared) and named beside its ■ in a word, "kept" or "shared", as its
piped lines say it, so it reads without colour (2026-12-18: the words under
it said "green" and "yellow" even with colour off); `shared_by_kinds` and
`kept_together_bytes` in its JSON;
`roots` gives running programs' total and splits them as the app does,
lists every root, and says "with others"; `why`, `impact` and `needs` list
everything rather than "… and N more"; `impact` says what a path is, when
it was added and what fills a folder; `installed` says what each group is;
`config` prints names whole; `preview` works out the cost unless
`--no-cost`, so it lists all an update changes, as compare does, the two
sharing their printing. Only `find` stays short: ranked results, as in the
app. Its store lines tell twins apart by the start of their hashes, as
the CLI's lists do, and say each one's state in words ("garbage", or the
kinds of root that keep it), with `kept_by` in its JSON and piped lines
(2026-12-18: `find jq` printed "405 KiB  jq-1.8.2" three times). CLAUDE.md now says the engine decides and the faces lay out.

### Comparing, and going back from it (2026-12-14)

`d` on one, then `d` on the other (since 2026-12-16; it was `d`, ↑↓, ⏎:
see "Comparing any two store paths"). On the comparison, the
heading says where `c` leads ("c: go back to 1", "c: switch to 3"), and
the `c` dialog has the commands to go to whichever of the two isn't in
use. Switching a system says it becomes the first in the boot menu, and
that picking it there, for one start, needs no command.

### Comparing any two store paths (2026-12-16)

What compares two generations compares any two store paths: generations
only pick which two. So `d` marks what's selected, a generation or a store
path in any list (installed, space, roots, search, what something needs),
and `d` on another, on any page, compares the two; `d` on the marked one
again forgets it. Two generations of one profile compare as generations
(with how to go back); anything else, a generation and a path included,
as two store paths.

It was first a mode, as comparing generations had been: `d`, the cursor
jumped to the likeliest other (a twin, another version), ↑↓ to pick, ⏎ to
compare, `esc` to stop. That kept both on one page, and the first thing
tried was to mark nix-tree in one generation's needs and look for it in
another's. A mode can't let you leave the page without making `esc`
ambiguous (stop, or go back?), so there's no mode: every key works as
ever while something is marked, and nothing moves by itself (two of one
name is `d`, `↓`, `d`). So it can't be forgotten, the bottom line starts
with what's marked ("⇄ marked: nix-tree-0.7.0", "⇄ marked: system 7"; narrower, "⇄
marked", and narrower still "⇄") on every page until it's compared or
forgotten, its row has ⇄ where it's listed, and the bar's `d` says
"compare" or "forget it" (never left out while something is marked).

The page puts the older first (as it came into the store), its title
"firefox 145.0 → 146.0", or the two hashes for two of one name. Only two
of one package are "the older" and "the newer"; two different things
(nix and nss-cacert) go by their names, "what differs, from nix to
nss-cacert", since neither is older than the other (2026-12-18; the
engine's `compare::sides` and `compare::heading`). Its rows
are those of two generations; the card says when each came, its size and
what both take with all they need. Two paths that need the same things
say so ("only their own files differ"), plainly, not as a warning, and
not "something nix-trek can't name", which is what two systems hide. `c` has `nix store diff-closures`
and `nix-trek compare`.

The CLI: `nix-trek compare <a> <b>`, two paths or names (resolved as for
`why`; numbers stay generations). Its JSON is compare's, with `old` and
`new` as paths (`path`, `name`, `added`, `size_bytes`) and no `profile`.
A generation compared with itself (`compare 1` where 1 is the only one, or
the one in use) isn't drawn as "from 1 to 1: exactly the same": it says
the profile has only that one, or to name another and which there are.
On the bar, `d` is the first to go where it compares paths, unless
something is marked: generations are where it matters most.

Along the way: a profile is found by the name it's listed by less "your "
(`compare bench 1 2` for "your bench"); a name's short ending (`.drv`,
or a panel's hash) stays whole when a row is tight, and the name gives
way.

### Deleted generations (2026-12-14)

Nix numbers generations on and never reuses a number, so a gap in the list
is generations deleted. Three reviewers out of five read "7, 6, 4" as
something missing, so the gaps are said, wherever they are, and never as a
row per generation: the profile's heading says "5–6 deleted" or "1–122,
125 deleted" (first in its note, so room drops the rest before it), and
the inspector of the generation just after a gap says "5–6 deleted
between 4 and 7" ("1–122 deleted before it" at the bottom). Help's "What's
a generation?" says why. The CLI's cleanup says "Deleted already: system
5–6" and its JSON has `profiles[].deleted` ranges.

### What frees each part of the space (2026-12-14)

Every row of WHERE THE SPACE IS says, on its card, what lets it go
(`freed_by` in the JSON): deleting old generations, removing links, a
cleanup. Running programs were often the biggest row, yet the programs
listed under them free next to nothing each, so a reviewer found nothing
to act on. Their card now says what the space is (files programs started
before a switch still use, or an open shell), that one at a time most
free little since they share it, and that it all goes once they stop: a
reboot does it. `nix-trek status` says "a reboot frees it" on that row.

### How it grew (2026-12-14)

On the generations page, with a generation selected, the map's pane is
its profile over time, newest at the top as in the list beside it (it ran
oldest first until a reviewer read the two against each other): a bar
each, as long as what it needs in all, the part that wasn't in the one
before (the one below) in the accent, and "998 MiB +270 MiB new" beside
it; the selected one marked ❯ and always in view. It shows which change
brought the bulk, and why deleting a middle generation frees little: most
of it is in its neighbours too.

The inspector says the bar's part in words, and what made it
(2026-12-17): "new here 131 MiB, not in generation 2", then each change
with what it brought that's new ("+ git 92.2 MiB new": its own new paths
and those of what only it needs, as the compare page counts git with
gettext), then "and 1.9 MiB new that several need, or the generation
itself" for the rest. A narrow screen has no room for the map, so the
number can't live only on the bar. "Shares 99.9% with 3" was considered
and dropped: it is the "+140 KiB new" again, and what deleting one gives
back is the list's "frees" column.

### ¹ Overview: the store at a glance

The space page asks two questions (2026-12-14). WHERE THE SPACE IS: the
buckets, adding up to the store. Under them, clean up is a button, the
cleanup page's own (a filled bar, its key `x` beside it), saying what it
frees; quiet, "nothing to clean up", when there is no garbage. Then WHO
KEEPS IT, a heading as plain as the first, not greyed: every root, and
what several roots keep together. Before, clean up was the first of three
links under a grey "look closer": an action, buried among places to read.

```
╭─ nix-trek ───────────────────────────────────────────── macOS · Nix 2.35.4 ─╮
│ store 43.8 GiB  ▕██▓▓░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░░▏  garbage 41.7 GiB │
│                  live 1.4 · shared 0.7 · garbage 41.7    gc frees it, safe │
╰─────────────────────────────────────────────────────────────────────────────╯
╭ ¹overview ──────────────────────────────────────╮╭ inspector ──────────────╮
│ WHERE THE SPACE IS                    adds up ✓ ││ ◆ garbage paths         │
│  ░ garbage (gc would free) 41.7 GiB  8,107 paths││   41.7 GiB · 8,107      │
│  ◆ only profile gens 1–13   612 MiB             ││                         │
│  ◆ system gen 42            488 MiB             ││ nothing points at them. │
│  ▣ shared by 2+ roots       701 MiB  glibc + 311││ mostly build-time deps  │
│  ◆ only build results        92 MiB  2 roots    ││ (BUILD minus RUN).      │
│  ◆ only running programs     18 MiB  nix-daemon ││                         │
│                                                 ││ x  collect garbage …    │
│ GENERATIONS        7 of 13 current · 1 → 7     ││                         │
│  ●──●──●──●──●──●──◉  ·  ·  ·  ·  ·  ·          ││                         │
╰─────────────────────────────────────────────────╯╰─────────────────────────╯
 $ nix-store --gc --print-dead | wc -l   (the new CLI only gives a count)
```

### ² Generations: the three-layer picture

The diagram becomes the view. Select a generation and all three
columns light up.

```
 GENERATION          LINK (= GC ROOT)        STORE                   FREES ALONE
 5  rg 14.1.1   ───► profile-5-link   ───►  …-profile ─► rg 14.1.1     52 MiB
 6  rg 15.1.0   ───► profile-6-link   ───►  …-profile ─► rg 15.1.0      0 B  shared w/ 7
▶7  (current)   ───► profile-7-link ◄ current …-profile                 —   can't: current
```

- One word: **generation**. The `history` number and the on-disk link name
  are shown beside it, so the three names visibly mean one thing.

**Going back** (2026-12-11): `c` on a generation leads with the commands to
switch to it, for a system, a profile, Home Manager, root's channels or your
own. For a
system "try it" comes first: it lasts until a restart. It says that the config
stays as it is, so that the next rebuild undoes it. Standalone Home Manager
leaves a generation of your profile without its packages at each switch:
going to one of those takes them away, the `home-manager` command too, so
the row says "without Home Manager" and the command says so. Their old
generations keep the same packages, so each profile's "all old ones
together" is small: under each, a line says what both's free together.

**Comparing** (2026-12-11): `d` on a generation, then pick the other and ⏎.
The cursor starts on the likeliest (the one in use, else the one before), so
`d` ⏎ is the usual comparison; esc cancels. (Until 2026-12-13, `space` marked
one and `d` compared the selected with it: nobody could tell which was which.
Since 2026-12-16 it's a mark again, to compare across pages, but one key,
`d`, does both, and what's marked is named on the bottom line of every
page, so there's no telling which is which to do: see "Comparing any two
store paths".)
A generation's inspector lists all it changed, scrolling (shift ↓ or `J`),
up to 40 lines and "d lists them all". It shows packages, and
for a system its services, files in /etc and kernel, worked out as for a
rebuild preview (section 15). `nix-trek compare 3 5` is the same.

**What a generation holds:** a system's packages are those of its
`system-path`, a Home Manager generation's those of its
`home-manager-path`. A profile's are its own, and Home Manager, when it
puts its packages in a profile (`nix profile` beside it, or
`useUserPackages` in a NixOS config), puts them there as one
`home-manager-path`: that counts as what it holds, beside the rest.
Installed, history, `d` and the rebuild preview all go by this. A channel's
version is the same for a whole release (`nixpkgs-25.11`), so in a
generation of channels it goes with the revision the channel says it was
made from (`.git-revision`), or the start of its store hash: an update is
"nixpkgs 25.11 (b6018f87da91) → 25.11 (…)", not "settings only".

### ³ Packages: what you asked for, what you got

| column | example |
|---|---|
| name, version | `nautilus 47.2` |
| how it got here | its **origins**, a set: `environment.systemPackages` in `modules/desktop.nix`, `services.x.package` in `modules/services.nix`; or **dependency** of 3 |
| size | `38 MiB with everything it needs` · `4 MiB alone` |
| declared at | `modules/desktop.nix` (file level; NixOS only) |
| profile entry | asked `flake:nixpkgs`, got `nixpkgs@a1b2c3` (24.11) |

### ⁴ Store: browse, typed, each path once

Tree view of a closure, **each path shown once**; repeats collapse to
"↑ shown above". Self-references are omitted. A package card shows both
closures:

```
 ● hello 2.12.3                                       package · high confidence
   RUN    5 paths    47 MiB   hello, glibc, libgcc, libidn2, libunistring
   BUILD  350 paths           gcc-15.3.0, bash, coreutils, … bootstrap-tools
          cached ✓  downloaded, not built: none of BUILD is needed
   BUILD-ONLY  345 paths: 312 still live (used elsewhere) · 33 garbage
```

**Built so far (browsing down):** Enter on any root or path opens *what it
needs*: its direct dependencies, each with what it "adds" (what only that
dependency brings in) and "with deps". Enter on a dependency goes one
level further down; the trail records the way. The full tree, the package
card and BUILD vs RUN are still to come.

**Built so far (why):** `w` on any root or path opens a *why* view, a
page rather than an Inspector tab:

```
 WHY IS zlib-1.3.2 HERE
   kept alive by 31 roots
   ◉ system, generation 6 (current)                        frees 8.6 MiB
   ◆ dev shell ~/seed/projects/webapp/.direnv/…           frees 45.2 MiB
     … every one of the 31, listed
     a root points at it directly: zlib-1.3.2 (in use)

   shortest route from a root
   ◉ system, generation 6 (current)                             15.7 KiB
     └ systemd-258.7                                             69.4 MiB
       └ zlib-1.3.2                                               144 KiB

   used directly by 35
   ● python3-3.13.12                       110 MiB                 system
   ● systemd-258.7                        69.4 MiB       system + running
```

The route is a staircase (2026-12-12): each step sits under the one that
needs it, as in a tree of folders. Drawn flat, with arrows, it read as
things side by side under the root. The indent stops growing after the
steps it has room for: two columns each, while a name of 24 and the
size still fit (ten in a list 58 wide), so names keep their room.

**Every route (`a`, `nix-trek why --all`; 2026-12-17).** `nix why-depends
--all` prints every route as one tree. But routes form a web, and a web
drawn as a tree needs cross-references: Nix repeats the step where routes
meet and stops there; ours said "↑ as above", then lettered the repeated
steps (`Ⓐ`, `→ Ⓐ`). Both were tried and read as puzzles: nobody should need
30 seconds to understand a page. So `a` answers the question behind it
instead, as a staircase from the root it counts from (the shortest
route's; a page with many roots must say which):

    all 10 routes from the root pass through system-path
    ◉ your bench, generation 2 (current profile)
      ⋮ 10 routes, through the 7 paths below
      └ system-path
        └ texlive-2025-env
          └ dvisvgm-3.2.2
    7 paths hold system-path
      ● dbus-1                3 routes

(or "15 routes from the root, no step in common", and the path right
under the `⋮`). Headings are short enough for 100 columns, a count before
a name, so a cut takes the name, which is just above, not the meaning.
Each holder says how many routes come through it, the most first; a root
among them is shown by whose it is, decided once (`report::root_at`) for
the app and the CLI. Going further up is `w` on one, which keeps every
route on: the app's usual step at a time, not a web at once. `a` puts the
selection on the route's root, where the two pages differ (on the roots
at the top it stays). `c` gives `nix why-depends --all` to check against,
and as the same answer from nix-trek `nix-trek why --all <path>`, for the
page and for the selection (`w` from here keeps every route on too); on a
why page of the shortest route they are `nix-trek why <path>`. `--all`
with nothing more to show says why ("it's the only route", or kept
through its recipe). No hashes beside names in the app: each path is there once, and
`w` follows the exact one. Two holders of one name say what holds each
("in system-units"); when that can't tell them apart, the name stands
alone and the inspector's full path tells them apart (the CLI and the
JSON's `twin_hash` keep the start of the hash). The CLI prints each row's full store path
after it (the route, the shared end, what holds it, its direct users):
going up is `nix-trek why --all <path>`, and a name alone can match
several paths, which it refuses (`dbus-1` matches 8). A terminal has the
width; a path that can't be copied is a dead end. The shared end is
found by going up from the path while it has one way in on a route
(`routes::all`, which counts the routes without listing them: glibc has
billions, and past 2^64 it says "at least"). Like why-depends it follows
references only; checked against it in the VM.

**Enter goes down, `w` goes up, `f` frees.** Enter (or →) always opens
what the selection needs, for a root as for a path, so every hop is the
same kind of hop, as in any dependency browser. `w` asks why it's here
(up). `f`, on a root, lists what removing it would free: a different
question, so it gets its own key instead of hiding behind Enter. (An
earlier build sent Enter on a root to "frees" and Enter on a path to
"needs", plus a `d` key for "needs" on roots; the trail mixed two kinds
of step and `d` was redundant.) `c` on a route step gives `nix why-depends` from the
route's root to that step. The route goes through what uses the path when
references reach it from a root as good (a current generation, else any
but a running program): a shorter way through recipes explains it worse.
Otherwise it follows gc, which keeps a live path's
recipe (keep-derivations) without a reference to it, and why-depends follows
references only. So the command starts at the root only when references
alone reach the step from it; otherwise at the path just after the route's
last step that isn't a reference (`nix why-depends glibc.drv the.patch`);
for a recipe kept that way there is no why-depends, only `--query --roots`.

**A root's own target is not "kept alive by 1 root".** That's true and
useless: every root keeps its own target. The why view says "it is a
root itself", then lists the *other* roots that need it ("also needed by
N roots, directly or through other paths"), or "no other root needs it".
When the path is held by a running program and other roots keep it too,
those roots come first ("kept alive by N roots") and "a running program is
using it too" after them: quitting the program wouldn't let it go.
"Kept alive by" always means every root whose closure contains the path,
not its immediate parents; those are "used directly by". The engine decides
this layout (`report::why_layout`, and `why --json`'s `itself_heading`,
`others`, `others_heading`, `running_heading`); the app and the text
only lay it out. "Used directly by" lists every user, garbage last, on
`why` and `impact` alike ("the last 2 are garbage", the engine's
`garbage_users_note`); `impact` used to count the garbage ones and not
list them, two answers to one question (2026-12-18). In the CLI's text
each user's state follows its name in words ("garbage", or the kinds of
root that keep it: `report::state_words`), as its ● can't say it without
colour.

**Search (`s`)** looks through the whole store by name as you type (every
word, in any order: `git 2.51`) or by a pasted path or the start of a hash,
live paths first, biggest first; Enter finishes typing, then `w` or Enter as
anywhere. A recipe (`.drv`) says "recipe" on its row and "a recipe, not the
program" in the inspector; when recipes are all the store has, the cursor
starts on nixpkgs' first result.

The original sketch of the why tab, which the
view above grew from:

```
 shadow-4.18.0                                74 MiB with everything it needs
 can't remove: the system refers to it directly (and 8 others use it)

 ▾ used directly by 9
   ● nixos-system-…                ← the system itself: this alone settles it
   ▸ system-path                   the systemPackages folder (sw)
   ▸ util-linux-2.41.4-bin         6 routes
   ▸ security-wrapper-… (4)        sg, newgrp, newuidmap, newgidmap
```

### ⁵ Roots & garbage

- Every root, **with a cause**: generation, build result, dev shell, running
  program (named), or unknown.
- `/proc` roots grouped into one row: "running programs (92)", expandable
  to process names.
- The sharing map at the bottom (section 2): space several roots keep
  together, grouped by exactly which roots. Built.
- Roots that hold no store path are counted and said under the list, as
  `nix-trek roots` says them: a running program's is at something being
  built or fetched; any other is a stale link (2026-12-18: the app had
  left them out, so "3 roots" could open on an empty list).
- `x` cleans up: "Cleaning up", above.

### The palette (`:`): ask a question from anywhere

```
 : which pg_isready      → postgresql 17.10   (bin/pg_isready)
 : why zlib              → opens the why tree
 : roots ~/repos         → roots under this folder
 : size                  → store total, with the command that computes it
```

`which` covers the "program → package" gap, hit twice in one day while
learning. It needs a file index: `nix-locate` if installed, otherwise a
search of the local store only, and it says which it used.

---

## 8. Commands and data output

Everything the app shows is a **query**, and every query is also a command.
The TUI is one client of the query layer; the CLI is another. They call the
same Rust functions and get the same structs. That's what keeps the JSON
from rotting: it isn't a side feature someone has to remember to update. It
*is* the data the screen is drawn from.

### The commands

```
nix-trek                         the full-screen app
nix-trek status [--watch]        the store at a glance: size, kept, shared, garbage, warnings
nix-trek installed               what is installed, and who asked for it
nix-trek find <words>            search the store and all of nixpkgs, and how to get what it finds
nix-trek preview [--rebuild|--release|--unstable] [--no-cost]
                                 what an update would change
nix-trek compare [<profile>] <a> [<b>]
                                 what differs between two generations (the system's, or a profile's)
nix-trek compare <path|name> <path|name>
                                 what differs between any two store paths
nix-trek cleanup                 what a cleanup would delete; asks before doing it
nix-trek roots                   every GC root, with its cause and what it frees alone
nix-trek together                space several roots keep together, grouped by which
nix-trek paths [--garbage] [--top <n>]
                                 every store path, or the garbage, biggest first, and what keeps it
nix-trek why <path|name>         who asked for it, every root that keeps it, the shortest route from one, its users
                                 (--all: every route, as `a` on the why page shows)
nix-trek needs <x> [--build]     what it needs directly to run (or build)
nix-trek closure <x> [--build]   everything it needs, at every level
nix-trek impact <path|name>      what keeps it, and what removing that frees
nix-trek config                  what each file of your NixOS config sets
nix-trek settings                nix-trek's own settings, and where each came from
```

An option that only one command has doesn't go with another: that is an
error, never ignored. With no command, nix-trek opens the app, so an
option that needs one (`--watch`, `--json`) is refused there too. There
is no `tui` command: the app is the bare `nix-trek`, and `tui` is an
unknown word like any other.

A word it doesn't know, as a command or an option, is a usage error that
names the one you most likely meant when one is a letter or two off
(`nix-trek instaled`: "did you mean `installed`?"; a third of the word's
length at most, so a short word isn't matched to anything), then lists
the commands as before.

A name (`why glibc`) means what is installed by that name, which may be
one of a package's outputs (`glibc-2.40-224-bin`). When the package itself
is in the store too, a line on stderr says which was taken and how to ask
about the other: by its name when that name means it alone, else by its
store path, so the command it gives always runs. Whatever else the name
matches is never hidden: stderr names it (recipes aside; two of one name
told apart by their hash), and the JSON and piped output carry it whole as
`resolved_from` and `alternatives`, so a script knows it was a guess.

**How `why` picks its route.** The shortest route from *any* root is often
useless: a running program that maps glibc "keeps" glibc in one step. So
the route comes from a current generation when one keeps the path, else
from any root except a running program, else from a running program, and
is the shortest from that kind of root. A root that points at the path
itself is reported as "held directly by", not as a one-step route.

**What a dependency "adds".** (Called "only via" until 2026-12-18; the
user couldn't read it, nor the "—" it showed for nothing: it now reads
"adds", and 0 B; JSON keeps `only_via_bytes`.) For a path P and its
direct dependency D: the part of P's closure reached only through D, which is what P would
stop needing without D. Computed from the dominator tree of P's closure:
D counts when it hangs directly under P and every other way into D comes
from below D (a cycle). Checked against brute force (drop the edge,
recompute the closure) on 150 random stores with cycles and
self-references.

These match the TUI's views and Inspector tabs one to one, so the TUI's
command dialog can show **two** equivalents: the raw Nix pipeline (to learn
Nix) and the `nix-trek` command (to script it).

`--help` is every command and option on one page. `<command> --help` (or
`help <command>`) is that command's alone: its lines of the page, the
options only it takes (and `--flake` for those that read a NixOS
config), one example that works on any machine, and a line pointing at
`--help` for the rest (2026-12-18; `why --help` used to print all forty lines). It's
cut from the whole page, so the two can't say different things.

### Three output modes, and no more

| Mode | When | Shape |
|---|---|---|
| **text** | default when stdout is a terminal | aligned, coloured, the same words as the TUI |
| **plain text** | default when piped | no colour, stable columns, one record per line, for `grep`/`awk`; the JSON's names and order (a line per field, or per thing listed); what the columns can't say goes to stderr, so a partial answer never passes for a whole one: a list cut at 50 (`find`), a part of the config not read (`config`), no config found (`installed`), no GC roots (`status`, each `--watch` reading) |
| **`--json`** | asked for | one JSON document, versioned schema |
| **`--json --watch`** | asked for | NDJSON: one JSON line now, and another each time the store changes |

Not YAML, TOML, CSV or anything else. Every format is a promise to
maintain, and `jq` turns JSON into all of them.

### The JSON contract

- **Versioned.** Every document carries `"schema": 1`. Adding fields is
  allowed; renaming or removing one means `schema: 2`.
- **Raw numbers.** Sizes in bytes, times as Unix seconds. The consumer
  formats them; we don't send `"1.2 GiB"` strings to be parsed back.
- **The same words as the UI.** `frees_alone_bytes`, `shared_bytes`,
  `held_elsewhere`. The vocabulary rule (one word per idea) applies to
  field names too.
- **Uncertainty is data.** `"estimate": true`, `"attribution": "inferred"`,
  `limits` saying what couldn't be seen. Never a guess that looks certain.
- **Errors are JSON too** when `--json` is set, with meaningful exit codes
  (0 ok, 1 query failed, 2 usage error).
- Documented in `docs/json.md`, and public: once a field is there, scripts
  may rely on it.

### Example: a desktop widget

A Noctalia plugin (QML) runs a command and reads its stdout. It can read the
whole output at the end, or line by line as it arrives. The watch mode is
built for the line-by-line case:

```
$ nix-trek status --json --watch
{"schema":1,"store":{"bytes":47029522432,"garbage_bytes":44775096320, …},"warnings":[{"kind":"gc_available", …}], …}
{"schema":1,"store":{"bytes":2254426112,"garbage_bytes":0, …},"warnings":[], …}      ← printed only after a gc
```

The plugin starts one long-running process and gets a new line only when
something changed, or when a reading that failed (the daemon restarting)
works again: that is tried by itself, after 5 s and then less often. The
store is never rescanned on a timer: every couple of seconds a handful of
`stat` calls check the database, profiles and root links, and only a change
there reads the store again. Running programs leave no such trace; their
roots are re-read with everything else. Idle, that costs no measurable CPU. The same output feeds a Mac
menu-bar widget, a status line, or an agent.

### Configuration: flags, environment, file

Every setting can be set three ways. Environment variables are first-class,
not an afterthought: in a container or CI job there may be no home folder
and nowhere to put a file.

| Precedence | Source | Example | Good for |
|---|---|---|---|
| 1 (wins) | flag | `--flake ~/config` | one run |
| 2 | environment | `NIX_TREK_FLAKE=~/config` | containers, CI, systemd units, a Noctalia plugin's process |
| 3 | config file | `flake = "~/config"` in `$XDG_CONFIG_HOME/nix-trek/config.toml` | a desktop user's lasting preferences |
| 4 | built-in default | `true` | |

- **One table defines every setting.** Flag, variable and file key are
  generated from it, so the three can't drift apart, and `--help` and the
  docs come from the same place.
- **Naming is mechanical:** key `flake` → variable
  `NIX_TREK_FLAKE` → flag `--flake`.
- **The config file is optional, never required.** No file means defaults.
  nix-trek never creates one unless you ask it to save something.
- **A setting it can't take is refused, never passed over** for the next
  source: a file key it doesn't know, or one set twice (TOML refuses it,
  and the first looks as if it counts), is named by its line, the first
  wrong line in the file; a `NIX_TREK_*` variable that isn't UTF-8 text is
  refused as a flag that isn't would be (an empty one counts as unset).
  Each is a usage error (exit code 2), as is a blank word where a path,
  name or search goes (`why ""`, from an unset variable in a script),
  which is refused rather than searched for.
- **`nix-trek settings` shows the effective settings and where each value
  came from** (flag, environment, file or default). Without it, three
  sources become a guessing game.
- **Standard variables are respected:** `NO_COLOR`, `XDG_CONFIG_HOME`,
  `XDG_CACHE_HOME`, and Nix's own (`NIX_REMOTE`, `NIX_CONFIG`), so it
  behaves like the `nix` it sits next to. The roots and a cleanup's
  `nix store gc` follow the store Nix uses, so the database read must be
  that store's: when Nix is set to use another (`NIX_REMOTE`, its `store`
  setting, `NIX_STATE_DIR`), nix-trek says which and stops, rather than
  show this machine's store as all garbage; `--source nix` follows it. A
  database given with `--db` that isn't that store's (a copy, say) can be
  looked at, but not cleaned up.
- No secrets live in settings, so variables leaking into child processes
  is not a concern.

Settings: `flake` (where your config lives), `color`, `source` (the
database or the nix command) and `db` (where the database is).

---

## 9. Visual language

### Glyphs: one per kind, everywhere

**Shape says what a row is; colour says its state.** Never one colour
tied to one shape: a yellow `●` is a shared path, a yellow `■` a shared
group. The help splits the legend in two, symbols and colours, with
colours shown as plain swatches so they don't suggest a shape; the
map's legend does the same, `█ kept  █ shared  █ garbage` (until
2026-12-18 it drew `■`, the shape of a group of paths). Help's two
halves are these two tables, in their order, and tests hold them
together (`tui/symbols.rs`): the shapes below are the legend's, and every
page of the fixtures draws each shape only in the colours its meaning
allows (`▲` always in `warn`), the legend's colours apart in 256
colours too; the CLI's colour tests (in `cli.rs`) hold each `◆`, `◉`, `●`
and `■` in the text to the engine's state for it. Help's legend had no
`accent` until those tests (2026-12-18).

| glyph | kind | example |
|---|---|---|
| `◆` | GC root, any but a generation | `./result`, a dev shell, a running program |
| `●` | store path (later: package) | `hello-2.12.3` |
| `○` | package that isn't in the store | search results; on Installed, one your config asks for that the next rebuild installs |
| `◉` | generation (a root a profile keeps) | `◉ 6 current`, `◉ system, generation 6` |
| `◌` | a generation that isn't there yet | `next`, above the generations |
| `■` | group of paths | the overview's rows |
| `▲` | something that needs your attention | `▲ wouldn't build`, a warning in the text |

A generation is a root too, but it is drawn as what it is: `◉` wherever
it is named, on its page, among the roots, on a why or an impact, and in
the CLI's text; `◆` is every other root. The engine says which
(`roots::Shape`, from a root's links), and both faces draw its mark.
Colour stays the root's state: blue in use, green kept, grey when it
frees nothing alone (on the generations page, grey when not in use).
Until 2026-12-18 a generation was a `◆` everywhere but its own page, so
one thing had two shapes.

Plain Unicode only.

The other marks say what happened or what to do, not what a thing is
(2026-12-18: the table above was all the app had written down). Help's
legend explains the ones you meet most, after the shapes and colours:
`+ − ~`, `•`, `✓`, `⇄`, `▸ ▾`, `❯`, `⋮` and a generation's `▇ ▚`. `❯` was `▸` until
2026-12-18, which also meant a heading that opens:

| mark | means | colour | where |
|---|---|---|---|
| `+` `−` `~` | added, removed, changed (a version up or down, or rebuilt) | green, red, blue | what changed in a generation, compare, the update page; the CLI's `compare` and `preview` |
| `•` | came with an update but was on disk already: not new, only now yours | green | the update page, `preview` |
| `✓` | all is well | green | home's status lines, "that's the latest", "nothing to change" |
| `→` | a way to a closer look; between two versions, became; on home, a status line that only informs | plain or purple; grey on home (blue until 2026-12-18, which is current's) | Space's links, "show them all", the update page's targets, `2.51 → 2.53` |
| `▸` `▾` | a heading that opens, closed and open | purple | Config, the update page, help |
| `❯` | the one selected, or what it keeps: a pointer, never a heading | as its row | the timeline's generation, a menu's choice, the groups the selected root keeps |
| `⇄` | marked to compare (`d`) | purple | the marked row, the header |
| `⋮` | the steps of a route not drawn | grey | why, every route |
| `└` | a step of a route, under what needs it | grey | why |
| `▇` `▚` | a generation's bar: in the one before, new (`▚` only without colour: until 2026-12-18 `▒`, which is also shared) | blue, purple | home's generations, the timeline, both legends |
| `━` `─` | a bar of size, and its track | what it measures: a state, or a generation's blue and purple; grey where it only counts or measures (home's installed and config panels: blue until 2026-12-18) | lists, home, cleanup's progress |
| `⌕` | the path the map is lighting up | | the map |
| `›` | where you are: the trail of pages | grey | a page's title |
| `⏎` `↑` `↓` `←` `→` | keys | purple | key bars, help |

The CLI's text paints the same marks the same way: a root's `◆` or `◉` as the
app's list of roots does (current blue, frees nothing alone dim, the
rest green), a path's `●` and the words saying what keeps it by its
state. Tests render every page of the fixture in both faces and check
each mark's colour against the engine's state for that thing
(2026-12-18: the route's root and a kept user had drifted).

### Colour: semantic tokens, not hex codes

| token | meaning |
|---|---|
| `live` | held by a root |
| `shared` | held by 2+ kinds of root; no one kind alone frees it |
| `garbage` | a cleanup would delete it |
| `current` | the generation its profile points to now, and nothing else: a bar that only counts, or a line that only informs, is grey (2026-12-18). Every profile has one, so the label says whose: "(current system)", "(current profile)", "(current channels)". A system the profile points to that isn't running (after `nixos-rebuild boot`) is "starts next", and the one running instead "running" |
| `warn` | needs your attention, with `▲`: orange, apart from shared's amber and garbage's red |
| `accent` | what you can act on: links, keys, the box the cursor is on; and what's new: the part of a generation's bar the one before didn't have, `◌` next. Purple; the help's legend has it (2026-12-18: it listed every other colour a shape is drawn in, not this one) |

One exception to "purple is new": change marks follow the usual diff
convention, `+` added in green and `−` removed in red (with `~` changed
in blue), as every diff tool draws them. A line of changes reads like a
diff, so the familiar colours win there; the marks themselves (`+ −`)
say it without colour. Decided 2026-12-18, rather than a purple `+`.
| `muted` | commands, hints, units; on the selected row a lighter grey |

One dark palette, in truecolor or 256 colours (themes are for later). In
256 colours a map box's shades keep their legend's hue, and kept's read
green at both (29 and 22: until 2026-12-18 the faint one was 23, a
teal). With
`NO_COLOR` or `--color never` the app falls back to shapes, fills (`▓`
kept, `▒` shared, `░` garbage, in the map, its legend, home's store bar,
home's biggest paths' bars and the CLI's `status` meter, which is solid
in colour as the store bar is; until 2026-12-18 the meter's `▓` meant
shared) and reverse for the selection and the box the cursor is on. A
garbage path in a list that mixes it with kept ones (why's users, a
search's results, what a garbage path needs) says "garbage" after its
name wherever no column says what keeps it, in colour too: a red `●`
alone said nothing without colour (2026-12-18). The garbage list, all
garbage, doesn't. The Linux text console
(`TERM=linux`, 16 colours) gets the same, unless colour is asked for
(`--color always`).

### Words and numbers

- **Every number says what it counts:** "frees alone", "with everything it
  needs", "shared with 3 roots". Never a bare size.
- **IEC units, always:** `MiB`, `GiB`. Plain ages: `3 days`, `1 month`,
  never `1m`.
- **Estimates are labelled** as estimates. "Unknown" is a valid answer.

---

## 10. Architecture and language

### Recommendation: Rust. Agreed, but for different reasons than speed.

Speed is a weaker argument than it looks. The slow parts are Nix itself
(evaluation, gc) and disk I/O, and any of these languages would wait on them
equally. What actually decides it:

| | **Rust** (ratatui) | Go (bubbletea + lipgloss) | Haskell (brick) |
|---|---|---|---|
| Looks out of the box | very good; canvas, braille, gradients; you style it all | best defaults; polish comes free | plain |
| Nix ecosystem | `nix-compat` crate parses store paths, NARs, derivations | little | some |
| Graph work (50k+ paths, shared-space credit, dominators) | `petgraph`, tight memory | fine | fine |
| Shared core for the assertion tool | a library crate both binaries link | a package; also fine | fine |
| Iteration speed | slower | fastest | slow |
| Contributors | largest Nix-tooling crowd | large general crowd | small |

**Rust + ratatui**, because the Nix tooling community already writes Rust,
there's a crate for the store's formats, and the graph maths is the heart
of the product. The cost is iteration speed. Go would get a pretty
prototype on screen sooner, but we'd be fighting it for the graph core
later.

### Shape

```
nix-trek/                    cargo workspace
├─ crates/trek-core          data layer: store graph, roots, generations,
│                            typing, size credit. Reports uncertainty, not verdicts.
│                            Queries return plain, serialisable structs.
├─ crates/nix-trek           ONE binary, three faces over the same queries:
│    ├─ cli                  text / plain / --json / --watch
│    └─ tui                  ratatui + crossterm
└─ (later) assertion tool    same core; subcommand or own binary, undecided
```

The TUI never computes anything the CLI can't print. If a number appears on
screen, there's a query that returns it.

### Where the data comes from: read the DB, write through Nix

**The rule: read the store graph straight from Nix's SQLite database,
read-only. Do everything else, and every change, through the `nix`
command.** The tool never writes to the store or its database, so it cannot
break anything that Nix would not break itself.

There are four ways to get the store graph:

| Approach | Speed | Breaks when… | Verdict |
|---|---|---|---|
| **SQLite, read-only** | fastest | Nix changes its schema (it has been version 10 for years; Lix uses the same) | **use for the graph** |
| `nix … --json` subprocess | ~20× slower, scales with store size | Nix changes its JSON (it has, between versions) | **use for everything else, and as fallback** |
| link `libnixstore` / the C API | fast | every Nix version change; C++ ABI; Lix vs CppNix | no: ties the binary to one Nix build |
| speak the daemon protocol | medium; one round trip per path | rarely (it's versioned) | maybe later, for remote stores |

#### Measured (2026-12-09)

| | Mac (5,394 paths) | VM (≈6,400 paths) |
|---|---|---|
| SQLite: every path + every reference | **0.02 s** | (no sqlite3 there; same schema) |
| `nix path-info --all --json` | 0.44 s | 0.45 s |
| `nix-store --gc --print-roots` | — | 0.04 s |

These are small stores. A desktop NixOS with 50k+ paths would take seconds
through the CLI, and still well under a second through SQLite.

#### How we read the DB without breaking anything

- Open with `mode=ro` + `PRAGMA query_only`: SQLite itself refuses any write.
- **Short reads only.** The DB is in WAL mode. A long-held read transaction
  doesn't block Nix, but it stops the WAL from being checkpointed. So: take
  a snapshot, close the transaction, work from memory.
- **Check the schema before trusting it.** `/nix/var/nix/db/schema` must say
  `10` and the tables must look right. Otherwise, fall back to the CLI and
  show a small "slow mode: unknown Nix DB schema" note.
- **Refresh on change.** The database is not the only thing that changes:
  a rollback moves a profile link without touching it, and `nix build -o
  result` of an existing path only adds a root. So nix-trek fingerprints
  the database, its write-ahead log, `/run/current-system`, the profile
  folders (the system's, yours under `/nix/var/nix/profiles/per-user`, and
  `$XDG_STATE_HOME/nix/profiles`, else `~/.local/state/nix/profiles`),
  `/nix/var/nix/gcroots`, and the targets of the live links in
  `gcroots/auto`. Not `auto/`'s own time: listing roots makes Nix delete
  its dead links, which is no change. Every profile a reading finds,
  wherever it is (`nix-env -p`, `nix develop --profile ./dev`), is watched
  too: its link and its generations' links, never its folder, which may be
  a project where editors and Git change files all the time. The
  fingerprint is taken before a reading, so a change while it reads is
  read again. A few `stat` calls every two seconds, nothing measurable.
  After a reading (sharing map included) nix-trek rests ten times as long
  as it took, 2 s to 30 s, before reading a change by itself: a build
  changes the store every second, and nix-trek takes at most a tenth of a
  core from it (on a 100k-path store touched every second: 2.3 s of CPU
  in 40 s, from 16 s). `r` reads at once. Running programs leave no trace
  there, so every view shows when its roots were read. A reading nobody
  asked for says nothing (a build can bring one every few seconds); `r` is
  answered with "refreshed".
- **Fall back automatically** for unreadable DBs or unknown schemas.
  The rest of the engine sees one normalised snapshot (paths, sizes,
  references, derivers, derivation outputs) and never knows which backend
  filled it.
- **Store location:** `/nix/var/nix/db/db.sqlite` is the default, not an
  assumption: `--db` / `NIX_TREK_DB` points elsewhere. A non-default
  `/nix/store` directory is not supported yet: a store whose paths are
  somewhere else is refused by both readers ("this store is at …"), not
  read as if its paths were in /nix/store.
- **Prove it in tests.** One test runs both backends on the VM and checks
  that they agree, so a schema change shows up as a red test, not a wrong
  number on screen.

#### Where each kind of data comes from

| Data | Source | Why |
|---|---|---|
| paths, sizes, references, deriver, ca | **SQLite** (`ValidPaths`, `Refs`) | the whole store in milliseconds |
| GC roots, including running programs | `nix-store --gc --print-roots` | only the daemon can see every process's roots; it's also exactly what gc uses |
| generations | profile symlinks on disk + `nix profile history` | |
| declared at | `nix eval` on `definitionsWithLocations` | NixOS only |
| closures of things not on disk (`nixpkgs#hello`, a binary cache) | `nix path-info -r --json [--store URL]` | the DB only knows the local store |
| real disk use when the store is optimised | `nix config show auto-optimise-store` and whether `/nix/store/.links` has anything in it, then file link counts | hard links make summed sizes overstate disk use |
| gc, deleting generations | `nix store gc` / `nix-collect-garbage` | **all writes go through Nix**, never around it |

### Platforms: NixOS first, Mac too

We build against **NixOS** first: it's where the interesting questions are
(system generations, drift, declared at). The Mac (plain Nix 2.35) must
work from day one for everything that isn't NixOS-specific.

- **Everywhere (MVP):** store, sizes, roots, profile generations, why, gc.
- **NixOS:** system generations, booted vs current drift, declared at.
- **nix-darwin / Home Manager:** later; their generations are just more roots.

A view never shows an empty NixOS-only panel on a Mac. It just isn't there.

Words follow the machine too (2026-12-18). The engine knows which it is
(`system::Machine`: NixOS, nix-darwin, which links /run/current-system on
a Mac, or neither) and words for it: `impact`'s caveat says "removing it
from your NixOS config", "your nix-darwin config" or, with neither, "your
profile"; the ways to install offer a system config only where there is
one; `--help` says `installed` reads a NixOS config, and `config` and
`--flake`'s flake are yours, only on NixOS.

On a Mac Nix finds what's in use with lsof: open files, not a process's
environment, so what an open `nix shell` or `nix develop` only has on its
PATH is garbage to it. The cleanup page and question, the help and the
garbage card say so there (close them first), and don't say "nothing in
use would be lost"; JSON has `open_shells_kept: false`.

---

## 11. Performance

Fast and lean from the first commit. These are budgets, measured, not
hopes. Measured 2026-12-10, and again 2026-12-17 where a figure says so,
on a synthetic 100,000-path, 900,000-reference store built with Nix's
schema (`cargo run --release -p trek-core --example bench -- 100000`), and
on the real Mac and VM stores. Its store names are like a real store's
(packages in outputs and versions), as naming paths costs what it does only
when they are. The 2026-12-17 figures are from a Mac busy
with other builds (load 10 to 16), so a quiet one does at least as well:

| Budget | Target | Measured |
|---|---|---|
| engine at 100k paths | < 300 ms | 2026-12-17: database read 115–120 ms + analysis 27–34 ms; the sharing map (TUI: after the first frame) 21–27 ms. The analysis was 68–84 ms and the sharing map 110 ms while each walked the graph once per root: both now walk it for 64 roots at a time (`graph::reach_many`), and the dominator passes stop after one where the graph has no cycle. Before its first frame with data the app also works out history and insights, the cleanup's groups and the projects. With 100 system generations of as many releases and 200 projects, insights, groups and projects took 38, 78 and 159 ms on the Mac one after another (the bench), 197 ms side by side. Now what a group of one generation, or a project whose links are all one root's, frees is taken from the analysis (what that root dominates) rather than walked again, and insights ask the cleanup for its choices once: 5–6, 2 and 4–6 ms (2026-12-17). A query once the store is read: the explorer is ready in 4–35 µs (it shares the snapshot's reversed references; it reversed them itself in 1.7 ms), what the biggest root needs takes 10–15 ms, why the most used path is here 9–10 ms, and every route from the biggest root to it (787 billion routes, `why --all`) 5–8 ms. **Missed, 2026-12-12 to 12-16**: listing what changed underneath each generation (as diff-closures does) took history to 1.5 s, reversing the whole graph twice per generation and naming every path of both closures afresh each time. Now the graph is reversed once per reading (`Snapshot::preds`), which package alone needs a path is worked out only when something under one changed, and each path is named once per reading (`PackageNames`): 118 ms on the Mac, 110 ms on the VM; `bench` times history and insights apart. `compare` lists the generations without what each changed (`history::generations`). **Missed again, found 2026-12-17, and met again that day**: the bench named every path `pkg-N`, all one package `pkg`, which hid what naming costs. With names like a real store's (a few outputs a package, each package in an older and a newer version, a tenth with no version), history took 1.6–1.7 s on the busy Mac, each generation's closure named, and which package alone needs each of its paths worked out, twice: for the change to it and the one from it. Now a closure keeps both (`Closure`), and a package whose versions and paths are the same on both sides is passed over before its versions are spelled out: 0.97–1.01 s. Still over: in the bench each generation changes some 2,400 versions, and what was left was mostly naming by string keys and finding owners (about 3 ms a closure each). Now two closures are compared first, a bit a path, and only the packages of paths on one side alone are looked at (in the bench some 3,700 of 17,000 a change); each path is named once per reading, its package and version kept as numbers, numbered in their names' order; and which package alone needs a path is worked out from what refers to it, for the paths asked about, not from the whole closure's dominators: 142–164 ms on the Mac at load 7.5 (`history_reuses_a_walk_without_changing_a_change` and a test against the old way, kept as its oracle, say it says the same). And as each change is apart from the others, up to 4 threads take a run of generations each: 52–56 ms (load 7.8; 160–172 ms on one thread). The bench stops counting heap bytes once it has measured them: its counts, shared by every thread, made 4 threads slower than one |
| memory at 100k paths | < 50 MiB | First reading: 39.8 MiB peak on Linux, sharing map included; heap peak 32.7 MiB, 33.6 MiB since the sharing map walks 64 roots at a time (2026-12-17, the bench on the Mac). **Missed during a refresh**: the reading on screen is kept until the new one is in, and with both held the peak is 82 MiB (Linux, `r` four times). Once a refresh is in, the app gives back what the reading before took (glibc keeps it otherwise): 39 MiB after four refreshes, where it had grown to 84. The Mac's peak RSS swings 43–55 MiB between identical runs (its allocator), so the budget is judged on Linux and on heap. **Missed, found 2026-12-18**: those figures were of the reading and the sharing map alone, as the bench stopped counting before the history. Everything the app works out before its first frame with data (the history, insights, the cleanup's groups, projects, and the sharing map after) took the heap to 52.4 MiB, 50.2 MiB of it kept: the bench now counts all of it in a process of its own (`heap`). Most of the history's was what each change's packages brought (`new_by`), kept for every package with a new path, some 1,900 a generation, where a change lists a few hundred and only those are ever looked up: now the history keeps only theirs (`the_history_keeps_what_listed_packages_brought`), 47.4 MiB peak, 43.4 MiB kept |
| first frame | < 100 ms | immediate; data fills in when Nix lists roots (40 ms on the VM, ~300 ms on the Mac, Nix's own time). **Missed, found 2026-12-18**: on the bench's store (100 system generations, 43,000 paths kept), every move of the cursor on the generations page took 58–61 ms, its timeline walking each generation's closure into a hash set. Now it takes each closure's size and what each change brought from the engine, which has them already: 4–5 ms (`the_timeline_says_what_walking_every_closure_says` keeps the walk as its oracle). And every frame of home took 12 ms there, and of the generations page 4–5 ms, writing out every one of the 2,400 changes of each generation shown to show the few that fit its line: now each is written out only when reached, 3–4 ms and 1.5 ms (`change_words_say_what_writing_out_every_change_says`). Typing a search on the Mac (whose list of nixpkgs has 152,000 packages) took 35, 16, 7.5 and 5.7 ms for `r`, `ri`, `rip`, `ripg`, each key searching the whole list on one thread: now on up to four, and without a list made per package ranked, 11, 5, 2.4 and 1.5 ms at load 8 (`a_search_split_between_threads_finds_what_one_does`) |
| idle CPU | 0% | 0.12 s CPU over 15 s, almost all of it the initial load |
| binary | < 5 MiB | 4.7 MiB (Linux, the package; it was 1.4 MiB when the app was a fraction of what it is). Most of it is the bundled SQLite, Rust's standard library and our own code; no dependency is big. Built for size, it would be 28% smaller (`opt-level = "s"`) but analysis 27% and history 48% slower, or 36% smaller (`"z"`) and two to three times slower (2026-12-16, the 100k bench): speed stays the point, so `opt-level = 3` stays |

Many roots count too, not only many paths (2026-12-18): with 50,000
roots keeping one path, `roots`, `why` and `impact` described each root
once for every other, about 2 s each in a release build. Holders are now
found by path (`Analysis::holders_at`); `crates/trek-core/tests/odd_stores.rs`
holds every document of that store, and of a chain 200,000 deep, to time.

The README's speed tables (2026-12-16) come from `scripts/bench.sh`, run
in the VM on a 42,975-path store, against nix-tree, nix-tree-rs and Nix's
own commands. The row Nix wins (two small systems compared) stays in: it's
what one reading for every answer costs, and a table that never loses
isn't believed.

The budgets stay even though an outside review called them premature: the
user asked for a fast, lean tool, and measuring them was cheap. Meeting the
memory budget took one round of work (no copies of the edge list; the
dominator pass reuses the reverse graph), not architectural contortions.

The original targets:

| Budget | Target |
|---|---|
| launch to first useful frame | < 100 ms at 10k paths, < 300 ms at 100k |
| idle CPU | 0%: redraw only on input, data change, or a running animation |
| memory | < 50 MiB at 100k paths |
| binary | < 5 MiB, static, no runtime dependencies |

How:

- **First frame before full load.** Draw the frame instantly; the pulse bar
  fills as the background thread finishes. You never stare at a blank screen.
- **Compact graph.** Store paths interned to `u32` ids, references in flat
  arrays (CSR), not a graph of heap objects.
- **"Frees alone" is a dominator tree.** A path is held by one root alone
  exactly when that root *dominates* it in the reference graph. One
  near-linear pass (Lengauer–Tarjan) gives every root's "frees alone" and the
  "shared" remainder, so the sizes add up by construction.
- **No async runtime.** A worker thread and channels. Async would add weight
  and buy nothing here.
- **Few, lean crates:** `ratatui` + `crossterm`, `rusqlite` (bundled SQLite,
  so the binary is self-contained), `serde_json` for the JSON documents and
  the `nix path-info` fallback, `rnix` to read Nix files. Every new
  dependency has to justify its size.

---

## 12. How we draw: it isn't ASCII

The good-looking terminal apps aren't drawing ASCII art. They use **Unicode
characters that act as pixels**, plus 24-bit colour. The terminal is a grid
of cells, and these characters split each cell into finer pieces:

| Technique | Characters | Resolution per cell | Used for |
|---|---|---|---|
| box drawing | `╭─╮ │ ╰─╯ ├ ┬` | — | panels with rounded corners |
| block eighths | `▏▎▍▌▋▊▉█` and `▁▂▃▄▅▆▇█` | 8 steps | meters that move smoothly, not in jumps |
| shades | `░▒▓█` | 4 levels | the live / shared / garbage bar |
| **braille** | `⠁⠃⠇⡇⣇⣧⣷⣿` | **2×4 dots** | line graphs, sparklines |
| **half blocks** | `▀` with different fg and bg colour | **1×2 pixels, full colour** | the map's edges, at half a row |
| truecolor | `ESC[38;2;r;g;bm` | 16M colours | gradients across a meter |

`ratatui` has all of these built in (`Gauge`, `Sparkline`, `BarChart`, and a
`Canvas` with braille and half-block markers). The look comes from
restraint: a small palette, gradients only on meters, and plenty of empty
space.

### No critter

A pixel-art panda once ate a bamboo that stood for what was left. Tried
2026-12-10 and dropped: it read as "swallowing something green" and sat on
the map. The map itself is the animation: each box disappears as Nix
deletes it.

---

## 13. Development setup

A dedicated VM for development.

| Where | What runs there | Rules |
|---|---|---|
| **`nix-trek` VM** (OrbStack, NixOS 25.11, Nix 2.31, flakes on) | building, tests, gc, deleting generations, seeding fake history | anything goes; rebuild it from scratch whenever |
| **Mac** (plain Nix 2.35) | editing; checking the Mac build works | read-only against the Mac's store |

- **Why a separate VM:** it can mount this repo (file sharing on), so
  `cargo` runs inside it on the real source with no syncing. It can hold the
  Rust toolchain. And the gc and delete features can be tested for real.
  None of that is safe on a machine somebody uses.
- **Toolchain from a flake dev shell** (`nix develop`) in this repo, so the
  same toolchain works in the VM and on the Mac.
- **A seed script** (`scripts/seed.sh`) builds a realistic store in the dev
  VM: profile generations, rollbacks, stray `result` links, garbage paths, a
  dev shell root. A fresh VM's store is boring; a scripted one is
  reproducible, and gives tests known answers ("generation 3 frees 52 MiB
  alone").

---

## 14. Permissions and limits

**Never fail silently.** If nix-trek can't see or do something, it says what, why, and
how to get it.

**Never wait silently** (2026-12-17). A load waits on Nix: its settings
(`nix --version`, `nix config show`, `nix store info`) and the roots
(`nix-store --gc --print-roots`, which on a busy Mac took 21 s alone, the
daemon looking through every process). Once one has taken two seconds,
the loading screen lists it under "reading the store…", and the CLI says
it on stderr on a terminal: "waiting for Nix to answer `nix --version`:
6 s, it gets 15" (`children::waiting_on`, `children::waiting`). The
settings get 15 s, and once one question goes unanswered the probe asks
no more (a wedged daemon answers none; asking each in turn added their
limits up, to about 45 s), and says what it assumed. The roots get no
limit: slow there isn't stuck.

### Hidden data is marked, never dropped

Measured on the dev VM (2026-12-09): as a normal user, Nix hides running
programs' GC roots. 92 lines came back as `{censored} -> …`; with `sudo`
they read `/proc/1/exe -> …systemd`. In the UI:

```
 ⊘ 92 running-program roots hidden (needs root) · s: show with sudo
```

Other cases: other users' profiles, `result` links in other people's home
folders, root's channel list (`/root/.nix-channels` is unreadable to a
normal user).

### Elevate one query, not the app

- **Reads:** run only the command that needs root, `sudo nix-store --gc
  --print-roots`, and use its output. Not even nix-trek runs elevated: the
  only thing with root is Nix's own command. The TUI asks `sudo -v` on the
  plain terminal first, then reads with `sudo -n` so nothing can prompt
  while the screen is drawn. Where sudo asks every time
  (`timestamp_timeout=0`), `sudo -n -v` fails straight after: then the
  app says so and names the terminal command to use instead
  (`nix-trek roots --sudo`, `nix-trek cleanup`), where sudo can ask.
- **Changes** (deleting system generations): one `sudo` command, shown in
  full before it runs.
- For either, the TUI suspends its screen so `sudo` can ask for the
  password normally, then resumes.
- Nothing else the app starts may ask on its terminal: git is told not to
  (`GIT_TERMINAL_PROMPT=0`), and ssh asks your own askpass program if you
  have one, else nothing. A private input that needs a password then fails
  with a message on the page, instead of a prompt drawn over the app that
  takes its keys.

Built in iteration 1: hidden roots are marked (CLI, JSON, TUI); a line in
the list of roots / `--sudo` elevates only `nix-store --gc --print-roots`;
the header shows "running as root" and a count of limits; a failed refresh
keeps the last good reading instead of showing everything as garbage. It
says so once (and to each `r`), the header says "couldn't refresh" while it
lasts, and it's tried again by itself after 5 s, then less often, up to
once a minute.

### If you run the whole app with sudo

Your choice; it works. nix-trek doesn't refuse, but:

- the status bar says **running as root**, all the time, and so does
  the first line of `nix-trek status` (`system.is_root` in its JSON and
  piped lines);
- it writes no cache or config files while root (so nothing in your home
  folder ends up owned by root). The one folder a preview needs (for a
  flake's updated lock file, and the Git setting that lets Nix read a
  repo someone else owns) is made only in a folder root owns: with sudo
  keeping your `$HOME`, not at all (2026-12-18: it was made there, owned
  by root, and nix-trek could keep nothing for you after);
- destructive actions still ask for confirmation, as always.

### What anyone made is read with care (2026-12-18)

Much of what nix-trek reads is somebody else's: a link's name (any user
can make a root), a project's flake.nix in the store, a flake.lock's
inputs of inputs, the list of nixpkgs and nix-index's file off the
internet, a database given with `--db`. None of it may crash nix-trek,
hang it, or put an escape on the terminal:

- **Shown as text.** Every name from outside goes through
  `roots::printable` (control characters and the marks that turn text
  around become `?`): a store path's name as the snapshot is made (Nix
  allows none in a real one), a root's target too, a package's commands,
  and the words an error quotes (`as_text` in main.rs, line by line).
  So does piped output and JSON, for those: what nix-trek reads them
  from (a crafted `--db`, a root's target) is cleaned as it is read.
- **No work that grows with the square of its input.** A source's
  flake.nix is read as Nix only in its first 4 KB (rnix takes seconds
  over some 64 KB and runs out of stack on thousands of `[`); copies of
  an input are looked for 64 inputs deep; option descriptions, names cut
  to their room and lists of roots are measured once.
- **Numbers at their limits are damage.** A path's size is at most
  256 TiB, and small enough that all of them add up; a release's year
  has two digits; ids far past the number of paths go in a map.

`crate::fuzz` holds a seeded xorshift generator and helpers; each parser
of outside input has a randomized test of thousands of made-up and
damaged inputs that keeps the ones that once failed.

### Limits, in one place

A small **limits** note in the status bar when anything is degraded, with
details one key away: hidden data, slow mode (unknown DB schema),
`nix-command` disabled, offline, update checks switched off.

One limit has no note, because nothing tells nix-trek it applies:
**temporary roots**. A Nix command that is running (an evaluation, a
build, a copy) holds what it uses as a temporary root, and gc keeps it;
those roots are the daemon's, and a normal user can't read them. So
nix-trek's garbage is exactly `nix-store --gc --print-dead`'s only while
no other Nix command runs; during one, paths it holds count as garbage
here and as kept there. They are gone when it ends, and a cleanup's
`nix store gc` asks Nix, so it never deletes them.

---

## 15. Update preview (built 2026-12-11)

> *"When nixpkgs moves, what will change on my system?"*

An update is **your next generation**, so that's where it is: the row
"next", above the current one, in Generations. Enter opens it.

| Step | When | Cost (measured on the dev VM) |
|---|---|---|
| **Is there a newer one?** | on opening "next" | 2–6 requests to channels.nixos.org, about a second |
| **What would my own edits change?** | Enter on "rebuild now" | 6 s; no network |
| **What would change?** | Enter on one | 1 s once its nixpkgs is here; 12 s (shallow Git) to 24 s (tarball) with the download |

- **A request that fails takes nothing else with it.** If one of
  channels.nixos.org's answers doesn't come (unstable's, say), the rest
  are offered as they are, and the page says what couldn't be asked
  (`unreached` in `--json`).
- **How:** the same config, evaluated with another nixpkgs "just this
  once": `-I nixpkgs=…` with channels, `--override-input` and
  `--no-write-lock-file` with a flake (`preview.nix`). Read-only: nothing
  is built (import from derivation reads only what is built already), no
  file of yours is written.
- **Packages are compared by name and version.** One whose name has no
  version, such as a wrapper made with `symlinkJoin` around chromium, is
  named with the version of what it wraps (`chromium-libsecret 145 →
  146`): the one its own name starts with, or the only version there is.
  With nothing to go by, it carries its store path's hash, never shown: a
  package your config lists whose hash changes is "changed inside"; what
  NixOS or Home Manager add themselves (`nixos-help`, `hm-session-vars.sh`),
  which change with nearly every update, isn't listed for it. Anything
  that fails reading it leaves its plain name.
- **Pure, as a rebuild is.** A flake's systems are read as
  `nixos-rebuild --flake` reads them, without `--impure`, so a config that
  reads files outside its flake fails here as it would there. Then it is
  read once more with `--impure`, offline. The rebuild preview lists "not
  without --impure" among what would stop it building; an update's lists
  it only if the update brings it, since it is there before it too. An update's first try downloads the new nixpkgs, and with it any
  other input that isn't on this machine yet; your config as it is is read
  offline.
- **A flake: every input updated** (2026-12-12). For a flake, the first
  preview is what `nix flake update` would do, nixpkgs and every other
  input (llm-agents, home-manager) at once, so nobody has to pick which to
  look at; it takes the place of "the latest nixpkgs". Nix writes the
  updated lock file into nix-trek's cache (`nix flake update
  --output-lock-file`, following its download for the bar), never beside
  your flake.nix, and reads your config with it (`--reference-lock-file`).
  The preview lists the inputs it would move and how much newer each is,
  from the two lock files. The row is there whatever: whether anything is
  newer takes fetching it all, which is the preview. The cost command to
  copy does the same in two steps with a lock file in /tmp, never naming
  nix-trek's own, which may not be there yet (2026-12-14).
- **Which nixpkgs:** the latest of what you follow, and, on a stable
  release, the newest release that is out and, last, unstable, with what
  moving there means: it's an option, not the next step. A release whose
  support has ended (a month after the next one is out, by the same date
  Config goes by; while the next one is late, not until it's out) is said
  to get no more updates. With channels, the nixpkgs a rebuild would use
  says the release (`.version`) but never `-small`: the channel list
  says that, where it can be read (root's `/root/.nix-channels` when run
  as root, else your own), so "the latest" of `nixos-25.11-small` is the
  small one's. Where root's list can't be read (anyone but root) and no
  list settles it, the channel is the version's guess, and every face
  says so: "couldn't read root's channel list: assuming nixos-25.11 (a
  -small channel would look the same)" (`have.channel_guessed`, a last
  piped line of kind `channel_guessed`). Never when a list said, or for
  a flake (2026-12-17). A flake's nixpkgs is found by what it is,
  not its name or how long that is: NixOS's own nixpkgs, by its address,
  then a fork named nixpkgs, then one whose registry name or address says
  nixpkgs; one that follows another input's is that one, and is
  overridden and updated there (`cfg/nixpkgs`). Of several, the one whose
  locked commit the running system was made from, when the flake's
  machine is this one; otherwise that first pick, said to be a guess
  ("a guess: nixpkgs-stable, one of 2 in your flake"). Its branch is taken
  for a channel only when it is NixOS's own nixpkgs (on GitHub, the
  registry's `nixpkgs`, or channels.nixos.org): a fork's `nixos-25.11` is
  not the channel's, so its latest is its own branch, read from its own
  address, and the branch name is never sent to channels.nixos.org. A flake is fetched the way its
  own flake.nix says, so whoever uses shallow Git shares the cache their
  updates use (5 s and 3 MB instead of 16 s and 69 MB, for six days of
  changes). It has to follow the *branch*: asking for commits by hash
  leaves Git no branch to compare with, and it downloads everything again.
- **What an update shows:** packages, yours first; a new kernel, since that takes a
  restart; what NixOS would newly warn about, such as renamed options; and
  what would stop it from building (`config.warnings`, `config.assertions`),
  in NixOS's words. Of warnings, only what the update changes: not old
  news. What would stop it building is all said, even when it's there
  before the update ("your config wouldn't build, with it or without"):
  a preview with none would read as if it would build.
- **Your own edits** ("rebuild now", the first row): the config as it is
  against the system that is *running*, so it answers "what will this rebuild
  do?" before it does it. Booted into a specialisation, the config is read
  for that specialisation (`specialisation.<name>.configuration`), since
  that is what runs. Names settle it: NixOS names what it makes after
  what goes into it, so if the config gives the running system's name there
  is nothing to rebuild, and the same goes for each service
  (`systemd.units`) and each file in /etc. A unit switched off is linked
  to /dev/null, so it goes. Packages are compared like with like: what the
  running system's `sw` refers to, against what the config's would (each
  package's outputs as `buildEnv` picks them, `doc` and all, and what they
  bring along); the same `sw` means the same packages, and a package `sw`
  would link nothing of (a font in `systemPackages`) is in neither. A file
  in /etc that is a folder of `sw` (terminfo) changes with the packages,
  which say so already: it isn't listed apart. A service of the config
  (`systemd.services`) that changes says what the rebuild does to it if
  it's running, as switch-to-configuration reads it: restarts it, reloads
  it (`reloadIfChanged`, as D-Bus) or leaves it as it is
  (`restartIfChanged = false`, or one that can't be stopped by hand).
  Anything else (a target, a timer, a mount, a unit only systemd ships)
  only says a rebuild may restart or reload it: those go by other rules. Enter
  always reads it again, since
  a config can be edited at any time, and it works without a network.
  What users are given counts too, with Home Manager's packages one by one
  when it puts them in the system (`useUserPackages`), on both sides; when
  it puts them in your profile instead, a rebuild shows as its service
  changing.
  For a flake it also lists the `.nix` files Nix silently leaves out because
  Git doesn't know them, each with the `git add` that adds it (the first
  20; more are counted, "+ 3 more files Git doesn't know"); one the
  config uses stops the preview, and the error names it.
- **One answer.** A preview comes to one of four, decided once in
  trek-core (`Preview::outcome`) for the app, the CLI and its JSON alike:
  it wouldn't build, nothing would change, here is what would, or
  something would change that nix-trek can't name (a user, a group, a
  startup script). Piped, stderr says which, so no output never hides a
  config that doesn't build.
- **What it doesn't:** what packages need in turn, an update's
  settings, your own profile. Each needs much more of Nix.
- **What it would download and build** (2026-12-11; unasked since
  2026-12-13): how much to download, the
  disk space against what's free, and what this machine would compile.
  Nix's own `--dry-run` answers, with your caches. Of what it would build,
  most is small files NixOS writes for every machine; a recipe with source
  code that doesn't call itself quick (`preferLocalBuild`, or `dontBuild`:
  made already, only put in place) is compiling, and only that is listed.
  What no cache has and Nix would fetch from where it comes from (VS Code's
  or NVIDIA's own download, source code to compile) has no size until it's
  fetched: it's named and counted beside the download, never left out.
  Offline, or with a cache out of reach, Nix plans to compile everything:
  that is said as an error, never shown as the cost. 15 s, and it leaves recipes in the store (4,500 of
  them for a new release). It used to ask first for that reason; now
  reads may write to the store and a button to press was one more wait,
  so it's worked out by itself once the changes are listed, after them,
  never before. A new preview lets the one being worked out go, and a
  refresh waiting to start over skips it. The choices are named plainly
  ("NixOS 26.11", "unstable"); what each means is in the inspector. The
  "next" row on Generations is drawn as a link, not a note. The disk space is
  what's needed at first, since old versions stay beside new ones; "after
  cleanup" takes off what only system generations keep and the download has
  another version of. It's an estimate, and errs on the high side. If it
  can't be worked out, the preview stays and says why (`cost_error`); nor
  is it worked out for a config that wouldn't build, or that gives what is
  running (`Preview::takes_nothing`, for the app and the CLI alike).
- **Everything that would change** (2026-12-13): the packages are what the
  config lists, so what they're made of, or what a wrapper holds, would go
  unseen. What it would take lists what would arrive; by package, against
  what's running, that's every other version that would change, sorted into
  your packages and everything else (what only a wrapper of yours would get
  is yours: `chromium` in `chromium-libsecret`), and how many are rebuilt at
  the version you have. What would go can't be told before
  it's built.
- **The map is the list, as it is now** (2026-12-13): every row's package,
  found by name in the running system, and selecting a row lights exactly
  those paths. Both come from one function. Before, the map was built from
  installed items and the highlight from the whole store, so jq and ghostty
  had rows but no boxes, and selecting them lit nothing.
- **Every number names what it measures** (2026-12-14). The map is "what
  it would replace, as it is now" (856 MiB); "disk space" is what arrives
  (1.4 GiB at first); "after cleanup" is "about 656 MiB more than now".
  Its row says "looking downloads ~43 MiB": nixpkgs, not the update,
  and MiB like every other size. A flake's update fetches every input
  that moved, which nothing sizes beforehand, so its row says "looking
  downloads the newer inputs", and its download counts up without an
  "of about" (2026-12-17). Once the cost is worked out, the row, the
  card and the list count the same whole preview (`UpdateState::best`);
  it said "48 changes" beside a list of 115.
- **It doesn't update.** `c` has the commands, for channels or a flake.
- **Never by itself.** Not even the check: home only says how old your
  nixpkgs is, from its date, once that is a month, or, as a warning in its
  place, that the release running gets no more updates (its name says the
  release, and the date its support ends follows from that). Asking
  nobody, home goes by that date alone: it can't know that the next
  release is late, which a check would, so in that rare case the two
  can disagree.
- **What it leaves:** a copy of nixpkgs in the store (about 190 MiB, named
  "nixpkgs-26.11"), as garbage, and a compressed one in `~/.cache/nix`,
  which no cleanup removes.
- NixOS only, for now.

## 16. Decisions

### Made

| Decision | Choice |
|---|---|
| Scope | the one question; a query engine with a TUI and a CLI as equal faces; assertion tool later, same core |
| Language | Rust, ratatui, cargo workspace with a core crate |
| Data output | text (tty), plain text (pipe), `--json`, `--json --watch` (NDJSON); versioned schema; nothing else |
| Closures and roots | full coverage incl. unbuilt installables, hard-link-aware sizes, sharing map; remote stores as a separate closure-inspection mode; logged confusions as acceptance tests |
| Accounting | exact definitions in section 3; GC impact and configuration impact never mixed; logical size now, allocated size later |
| Provenance | a set of origins per package, each with a confidence; file level first |
| Name | `nix-trek` (provisional) |
| Views (MVP) | overview, generations, packages, store, roots & garbage |
| Rebuild view | not in MVP: not part of the one question |
| Safety | read-only by default; every destructive action previews its effect and shows its command |
| Platforms | NixOS first; Mac (plain Nix) works for everything not NixOS-specific |
| Data | store graph from SQLite, read-only; roots, eval and every write through `nix`; automatic CLI fallback |
| Performance | budgets in section 11, measured on a synthetic 100k-path store; all met but memory during a refresh and history's changes underneath, before the first frame |
| Drawing | Unicode blocks, braille and half-blocks with truecolor, via ratatui |
| Critter | none: the panda was tried and dropped; boxes vanish from the map instead |
| Permissions | never fail silently; mark hidden data; elevate Nix's one command (`sudo nix-store --gc --print-roots`), never nix-trek; running as root allowed, flagged, no files written |
| Configuration | flags > environment (`NIX_TREK_*`) > optional config file > defaults; one table generates all three; `nix-trek config` shows where each value came from |
| Update preview | the generation above the current one; nothing checked or fetched until asked; yours first |
| Dev setup | dedicated `nix-trek` VM for building and destructive tests, seeded by script; the Mac's store is read-only |

### Open

- **Declared at, line level:** feasible at all for `systemPackages`?
- **Assertion tool:** `nix-trek check`, or a separate binary? With a shared
  query layer, merging is cheap; keeping it separate keeps each tool to one
  question. Decide when we start it.
- **Mouse:** iteration 1 is keyboard only. Mouse capture stops the
  terminal's own text selection, which matters for copying store paths;
  decide with that trade-off in view.
- **Allocated disk size:** walk the store's inodes (slow on big stores), or
  only on request?

---

## 17. Status and next steps

### Iteration 1 (2026-12-10): done

The engine, the CLI and a first full-screen app. Built in the order the
outside review argued for: the answers first, checked against Nix, then
the screens.

| Piece | State |
|---|---|
| store snapshot from the database, with `nix path-info` fallback (three JSON shapes) | ✓ tested: both backends agree path for path |
| GC roots with kind, attribution, read time; hidden roots marked | ✓ |
| garbage / only / shared breakdown that adds up | ✓ tested: garbage set equals `nix-store --gc --print-dead` on Mac and NixOS, while no other Nix command runs (section 14) |
| frees alone per holder (dominators), impact per path | ✓ tested against brute force |
| `status`, `roots`, `impact`, `config`; text, plain, `--json`, `status --watch` | ✓ |
| settings from flags, `NIX_TREK_*`, config file | ✓ |
| TUI: pulse bar, overview, roots tab, trail with drill-down (what a root frees → what uses a path), inspector, command dialog, help, copy, sudo, live refresh | ✓ |
| performance budgets | ✓ measured, section 11 |

### Since iteration 1

- The overview groups the kinds of root under one "kept by one kind of
  root" heading instead of starting every row with "only".
- `c` opens the command dialog (section 6) in place of the command strip;
  category rows get their closest real command (rule 6).
- The help legend explains every colour of a root's mark: a root, the
  current generation, and a root that frees nothing alone.
- `nix-trek why`, `nix-trek needs` and `nix-trek closure` (section 8),
  with `--json`.
- The inspector says where a path **came from**: the cache that signed it,
  built on this machine, files put in as they are, or copied here with no
  signature. It is never a warning: what came with an installer or a machine image is
  unsigned and fine. `c` has `nix store verify` for whoever wants to check.
- The inspector shows where a path sits, each line with its direction:
  `↑ kept alive by` N roots at any depth, `↑ used by` N paths directly
  (its parents), `↓ needs` N paths directly (its children). Three
  different counts; without the arrows "used by 4" read like a
  contradiction of a list of 2 children.
- `c` is a menu: the selection's why / needs / size / roots commands, the
  page's own command, and the nix-trek equivalents (section 6).
- The sharing map at the end of the roots tab, and `nix-trek together`
  (section 2).
- A path a root points at says whose it is in every list: `profile  your
  profile, generation 5`. Each generation's environment is a separate
  store path with the same name, so four rows of "profile" looked like
  one profile listed four times.
- Inspector labels share one column, so "↑ kept alive by" no longer runs
  into its value.
- `a` on a needs page switches between *direct* (one level down, the
  default) and *all*: the whole closure as one list, biggest first, the
  path itself included so the rows add up to "with deps". It is never cut
  short. A switch, not a page: same question, two depths, same place in
  the trail. `nix-trek closure` prints it (`nix-trek needs` prints
  the direct level: in Nix a closure is always everything, at every
  level, so the two have separate names) and `c` offers
  `nix path-info -r`. This is what a path needs to *run*.
  The page's help explains the two side by side, with an example.
- `b` on a root or a path opens what it takes to *build* it: the recipes
  and plain files its own recipe (`.drv`) uses, and how much of what they
  make is on disk (— when it isn't here). `a` switches direct / all here
  too. A page about one package, not a tab. Enter on any `.drv` opens the
  same page, since what a recipe needs is what its build uses. The key
  bar offers `b` only when the recipe is here. `nix-trek needs --build`
  and `closure --build` print it. Finding the recipe: the recorded deriver
  can name a `.drv` that isn't here while another that makes the same
  output is, so nix-trek looks through every recipe's outputs (Nix:
  `--valid-derivers`).
- **What a generation changed** compares the packages in the environment
  itself (the system's `system-path`, a profile's own list), not all the
  hundreds of paths behind it, and treats a package's outputs (`-man`,
  `-doc`) as one package, but for a terminal's description: NixOS installs
  `ghostty-1.3.1-terminfo` for terminals you may not have, so it is
  "ghostty terminfo" everywhere, never "ghostty". A system's kernel and people's own packages
  (which NixOS keeps apart) are always named. With the same packages it
  names the services and files in /etc that differ instead (`~ sshd`), and
  only when there are none of those "settings only". Everything else whose
  version changed, at any depth, is listed too, as `nix store diff-closures`
  sees it (2026-12-13): a wrapper of your own, `chromium-libsecret`, keeps its
  name while chromium inside goes from 158 to 159, and the list mustn't miss
  what the map shows. Two sections, each by name: **your packages** (what
  your config lists or switches on), then **everything else**. The engine
  decides which is which (`update::is_yours`, `installed::your_names`,
  2026-12-14): what it knows of a package, then what Installed has read.
  `nix-trek compare` doesn't read your config, to stay quick and the same
  every run, so it splits packages from what they need instead. What only one
  package needs is part of it, on its row and by its own name: `nautilus`
  "libcloudproviders 0.4.1 → 0.4.2", never as nautilus's version, which didn't
  change. Packages only rebuilt at the same version (a new copy on disk, as
  the map shows) are one line at the end: "and 50 rebuilt at the same
  version: 2.1 GiB new". Selecting a row lights up all of its package on the
  map. Until your config has been read nobody can tell which are yours: one
  list. A package that is itself new, or gone, keeps what only it needs
  under it, in a row that opens: git "new, 2.51.2", then "▸ 38 more it
  needs  23.8 MiB" (gettext, perl's modules). Enter or → opens it to list
  them, biggest first, each with its version and size; ← closes it, or from
  one of them goes up to it, as folds do on the config page. Each lights its
  box on the map and opens as any package; the fold row lights them all,
  and git's row lights them with git. A wrapper's row (chromium-libsecret,
  "chromium 158 → 159, and 2 more") opens the same way to list all it holds.
  Last, "▸ 28 more store changes, without versions" lists everything else
  `nix store diff-closures` does: unit files, settings, wrappers (the
  setuid chsh and passwd), scripts, and the systems themselves; what has no
  version is listed when it came or went, or changed size by more than 8
  KiB, as Nix does. Services and files in /etc above are some of these again,
  by the names they have on the system. The rule: everything diff-closures
  lists is on the page, folded where it makes sense, never left out; a
  live test (`comparing_generations_names_all_diff_closures_lists`) checks
  it for every pair of the system's generations (2026-12-14). An update's
  preview is held to the same rule once its cost is worked out: the new
  system's every path is known without building it (what is on disk from
  the store, what would be downloaded from what the binary caches say of
  it, what would be built from its recipe, but for the tools and sources
  that build it), and the same steps as between two generations make the
  page, folds and all. Before that, it lists what Nix's own read of the
  config names. Checked in the VM against diff-closures of the update,
  built: none of its 322 lines missing; 18 more listed, as what would be
  built can only be guessed at (2026-12-14). The sizes diff-closures
  prints are there too, from the engine (2026-12-14): what each name takes
  before and after, and the closures in all; the CLI says them (a change
  without what it brought shows "+68.4 MiB", the total "in all: 916 MiB →
  1.1 GiB (+211 MiB)"), its JSON and piped lines carry the numbers. The
  app says them too: "in all" heads the list, a row that stayed ends with
  how it grew ("+84 KiB"), one that came or went with what it takes, each
  rebuilt one with its growth, and the inspector has "size 1.2 MiB → 1.3
  MiB (+84 KiB)". What a package brought once vanished:
  git's own row said it all, so they were dropped (fixed 2026-12-13, checked
  against diff-closures in the VM, generations 1 → 7). One that is new as
  yours but was on disk already, for something else, says "now yours", not
  "new", and is marked • rather than + (2026-12-14): + read as a download.
  A package whose own version stayed but whose insides changed says so:
  "man-db  via groff 1.23.0 → 1.24.2" (`via` in the JSON), where it read
  as if man-db became groff (2026-12-14). The "rebuilt at the same version" line is a row (2026-12-13), and
  opens the same way to list them by name (2026-12-14): selecting it, or one
  of them, lights their new copies (between generations) or the ones
  running now (an update), and its card says what rebuilt means.
  On Installed, a package of one path fades the rest of the map as one
  of several paths does (2026-12-13): mkpasswd, too small for its own box,
  left the map bright while ncurses, with its manual, faded it.
  What has no version on either side isn't listed, even when it came
  or went: those are mostly settings, and wrappers can't be told from them
  by name. A profile's or Home
  Manager's, whose services and files aren't compared, says "same
  versions" instead. The filter finds a row by these words as it shows them.
  A package whose version changed is marked `~`, as a service is: a
  version can go down as well as up.
- **Status** (`insights.rs`; on home): what can be cleaned up and its biggest
  piece, what the older generations cost, the one other thing holding the
  most, a pending restart, a release that gets no more updates, which
  generation it booted into. A system generation the profile points to but that isn't
  running (`nixos-rebuild boot`) "starts at the next restart", never "no
  restart needed". Only what matters: identical generations are left to the
  list ("same as 3"). Never more than eight.
- Home, Generations and Space replace the overview and roots tabs; the
  header is one line; `?` is per page, with topics that open (section 7).
- Generations with identical contents share one store path and so one row;
  it names them all ("system, generations 3, 5"). It used to name only
  one, so the other looked missing.
- **Other users' profiles** show without sudo, named after them ("bob's
  profile"), on home and Generations: Nix lists every user's roots and the
  store is readable by all. Only which generation they use is private
  (it's a link in their home), so their newest stands in and says so, and
  theirs don't count as "older generations". Tested with a second user.
- Lists that hold several profiles divide them with a purple heading and
  a line across; bold text alone disappeared among the packages.
- The key bar shows only the keys that work on the selected row: no `w`
  or `y` on a bucket or a group, no `f` on a path no root points at.
- In the app: the why view (`w`), what-it-needs (Enter) with "adds"
  sizes, and search over the whole store (section 7, Store). Measured
  on a 100k-path store: needs 10 ms, why 5 ms, search 4 ms.

### Next, in order

1. ~~**New frame and help**: home, Space, `?` per page.~~ Done.
2. ~~**Generations**: what changed, in plain words.~~ Done against the
   generation before; `d` compares any two.
3. ~~**Installed**: what you declared, your profiles, what came with NixOS.~~
   Done: `definitionsWithLocations` tells them apart (section 7).
4. ~~**Cleanup**, inside Space: preview, then gc; chosen
   generations too; the boot menu.~~ Done (section 7).
5. ~~**Find anything**: search that also answers "which package gives me
   `pg_isready`?".~~ Done (section 7).
6. ~~**Update preview**: what an update would change.~~ Done (section 15).
7. ~~**More of the one question** (2026-12-11): preview your own
   edits; go back to a generation and compare any two; the config page
   (flakes, Home Manager); what an update would take; old projects and
   /boot in a cleanup.~~ Done.
8. ~~**Try it all on a real machine**.~~ Done 2026-12-11.

### Later (ideas worth keeping)

- A graph export of the sharing map (`nix-trek together --dot`). Parked
  2026-12-10: a drawn graph of roots and shared groups gets hard to read
  fast, and the list answers the same questions. Revisit if someone asks.
- **Configured vs current vs booted**: three states, not two. *Configured*
  needs an evaluation; current vs booted is already shown.
- **A package's history across generations**: added, updated, removed,
  per generation.
- **Why is something missing?** The inverse of "why is this here", and the
  bridge to the assertion tool.
- **Compare two hosts' closures** (any two store paths compare now,
  2026-12-16; two flake hosts would need building or evaluating first).
- **Allocated disk size** with hard links counted once.
- **Reading only what a command asks about** (weighed and left,
  2026-12-16). `nix-trek compare 6 7` takes 85 ms on a small system,
  `nix store diff-closures` 38 ms: nix-trek reads the whole store (56 ms
  at 43k paths) and lists every root (28 ms) first; the comparison
  itself costs almost nothing. Reading only the two closures (one
  recursive query) and the two profile links would take it to ~20 ms.
  Left because every answer coming from one full reading is what makes
  the app and every command agree: names depend on the whole store (twin
  hashes, better names that come from a path's deriver), so a partial
  reading could name things otherwise than the app, and it would be a
  second loader to keep right forever, for a difference nobody feels.
  Worth it if `nix-trek compare` (or `closure`, `needs`) is ever called
  in a loop, where 65 ms a call adds up.

The test of it all: each confusion in section 2 should be answerable from a
single screen.

### Home: a panel a tab (2026-12-17)

Home listed every generation of every profile and every installed
package's name: busy, and more of it the more you had. Now each tab has a
panel that is a picture of it, and the pages are for working with them.

- **Only status can be selected.** It's what you act on; the panels are
  to look at, and their keys (shown in their titles) open the pages. On
  the smallest screen, the last status line brings the rest into view.
- **Generations as the generations page's bars,** a line each: as long as
  what it needs in all, what the one before didn't have in purple, the
  rest in the blue of the one in use (green said "kept", which these
  bars aren't). What changed is written on the bar in white, cut where
  the bar is short (after it when too short for any). A profile's first
  generation, all new, says "first" (on the bar, in the list, and in its
  "what changed": everything in it is new); one whose older ones were
  deleted says "oldest kept" (2026-12-18: both said "oldest", beside a
  bar the legend calls all new). Every other bar a
  shade deeper, so neighbours stay apart (an underline in the
  background's colour made a gap, but some terminals can't colour one);
  a blank line between profiles. In a 256-colour terminal the deeper
  shades are the cube's nearest colours. Without colour (`NO_COLOR`) the
  two parts are two shapes, ▇ before and ▚ new (2026-12-18: was ▒, the map's "shared"), as the map draws its
  kinds, with the words after the bar; the generations page's timeline
  and both legends do the same (2026-12-17: before, home's bars vanished
  and the timeline's parts looked alike). As many as fit, newest first, a profile
  at a time in turn; no "3 shows all", the title says 3. The text-beside
  version and a sparkline of sizes were tried: the first gave the words
  too little room, the second was flat (generations hardly differ in
  size) and read as noise.
- **Installed as counts:** a bar per place, how many packages ("2
  packages", never a bare "2"), and what
  the lists hide (`installed::notable`): "1 in more than one version:
  fuse", "1 installed in more than one place: man-db" (your own places
  only; counting what NixOS brings anyway said 63).
- **Config: what it brings onto the disk** (`installed::config_cost`):
  a bar per file (what it lists) and per setting that switches packages
  on, each package's "takes up" added up, against "NixOS by itself".
  Under it "53 settings · 6 already the default · 1 seems to do nothing",
  from the reading an earlier run kept (a file, no Nix: home never starts
  one; with none kept, no line).
- **Nothing blank, at any size.** Wide, the panels that grow share the
  height: status, generations (all, if they fit) and biggest paths in
  the rest on the left; the map on the right, with installed and config
  under it as tall as they are (config, then installed, give way so the
  map keeps half). Narrow, installed and config go under the generations
  when they fit.
- **Names whole before long bars.** A panel's names (whose generations,
  where packages come from) take the room they need while the bar keeps
  16 cells; only past that does a name lose its middle. With a fixed
  share, a screen of 100 said "your sy… config" and "your …ofile"
  beside bars with room to spare (2026-12-18).
- The CLI's `installed` says the same: "what your config brings", the
  two facts, and in JSON `config_cost` and `worth_knowing`.

### Counts name what they count (2026-12-13)

"Things" said nothing. The map and Home count **paths**, the word the
inspector already used; a config list counts **items**; what programs hold
is "N in use by running programs"; the config's "worth a look" says "N to
check". Prose keeps "things" where it's plain English.

### Naming hidden programs (2026-12-13)

The "name hidden programs" link is where the programs are: on their own
page, and on "all roots" only when they aren't folded there. It says
"runs sudo", not "asks for your password": sudo may not ask. A link Nix
won't name reads "a running program (only sudo can name it)", or, where
sudo can't either (macOS), "a running program, which Nix can't name
here". A root's
links on its card are grouped by process: "process 1", then a table of
each link and what it means (`/proc/1/exe  runs it`, `maps  has it
loaded`), up to 40 lines, since the card scrolls.

### Running programs: together, not one at a time (2026-12-13)

One at a time, almost every running program frees 0 B: the system keeps
the same path, or other programs use it too (an old glibc that dozens of
them loaded). The page now starts with what they keep together and that a
reboot frees it, then splits them: "keep something no other root does"
(worth restarting) and "also kept by other roots". A root's card says why
stopping it frees nothing: which kinds of root keep the same path, or
that only other running programs do. A "frees" page that frees nothing
names who else keeps it and lists, and maps, what it needs.

That verdict is the page's answer, so it stands out (a heading, not a
grey note), and the other roots at the same path are root rows: their
diamond, their card, Enter to their page. "What it needs" leaves the
root's own path out, as the needs page does, so both give one count
(7,407, not 7,408 and 7,407).
