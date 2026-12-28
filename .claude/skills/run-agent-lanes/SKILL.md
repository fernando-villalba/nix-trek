---
name: run-agent-lanes
description: How to run many agents on nix-trek at once without them colliding or landing bad commits — lanes split by the files they own, each in its own worktree reset to a named commit, gentle builds, a judge agent per wave, cherry-picking commit by commit, merge conflicts resolved by keeping both sides' intent, the full check on a quiet machine, and a short list of real decisions for the user at the end. Use this whenever the user asks for a broad sweep (refactor, audit, "find bugs everywhere", "optimise as much as you can", "keep busy for a few hours"), asks for several agents or a workflow, or the work is too big for one context and splits by area.
---

# Running agents in lanes

A broad sweep (refactor everything, find every bug, audit the docs) is too
big for one context, and agents editing the same files in parallel make a
mess. On 2026-12-17 three waves (10, 5 and 6 lanes) landed 215 commits
this way, with no revert needed. What made that work, and what went wrong
along the way, is below.

## 1. Split by files, not by topic

Give each lane the **files it owns**, listed exactly, and a focus. Two
lanes editing one file conflict at merge time; two lanes owning one
*topic* (say, "the CLI" and "JSON") end up in the same files anyway.

A split that worked for the first wave:

| Lane | Owns |
|---|---|
| cli | `nix-trek/src/{cli,main,settings,style}.rs` |
| report | `trek-core/src/{report,commands,format}.rs` |
| packages | `installed, history, nixpkgs, inputs, flake, projects` |
| gc | `cleanup, cost, roots, analysis, graph, sharing, children, build` |
| update | `update, rebuild, system, compare, watch, progress, load, dirs, *.nix` |
| store | `store, config, syntax, insights, explore, routes, fixture, lib`, tests, examples |
| tui-core | `tui/{mod,app,keys,narrow,lists,menu,find,clipboard}.rs` |
| tui-draw | `tui/{rows,ui,home,treemap,map,inspector,theme,timeline,source}.rs` |
| tui-pages | `tui/{update,cleanup,config,compare,help}.rs` |
| docs | README, CONTRIBUTING, CLAUDE.md, docs/json.md, `docs/design/design.md` (facts only), skills, scripts, CI, flake.nix |

Tell every lane that isn't docs: **don't edit the docs**; report what they
need (`docs_needed`). And: **don't fix across lanes**; report duplication
that spans files you don't own (`cross_file`). The second wave is made of
those reports, grouped again by files (names and cutting; engine logic
out of the faces; gc and speed; infrastructure; docs).

**A list of items (approved fixes, review findings) splits by item, and
the plan does the file work.** Before launching, find every file each
item touches (`rg` its words, its function, every face: engine, app,
CLI, JSON, docs) and give the item **whole** to one lane, with all those
files in its list; items that share a file go to one lane, or one after
the other. A feature cut across two lanes ships half: UX 26's line on
home was, since the lane that had the item didn't own home.rs. A lane
that finds it needs a file it wasn't given doesn't edit it: it reports
that part as **blocked**, which the merge then acts on (section 4).

## 2. What every lane is told

Put it once in a shared preamble (see the scripts of 2026-12-17's
workflows for a full one). The parts that mattered:

- **`git reset --hard <sha>` first.** Worktrees made by the Workflow tool
  can start from an older commit than main: two lanes did, and their
  commits conflicted until they rebased. Name the exact commit, pasted
  from `git rev-parse HEAD`'s output, never typed: a full id half
  remembered (right first seven characters, wrong rest) sends every lane
  to a commit that doesn't exist.
- **Behaviour:** no visible change except a clear bug fix or faces
  brought into agreement; proposals go in `proposals`, not in code. JSON
  fields are never renamed or removed; new piped columns and lines go at
  the **end** (a judge caught new lines put in the middle).
- **Safety:** never write to the store, no gc, delete, rebuild or sudo,
  no `scripts/vm.sh` or `scripts/check.sh` (lanes share the VM and the
  machine).
- **A test that fails sometimes is a finding**, reported with its
  timings or trace, never "noise" or "load" (see land-a-change, "A test
  that fails sometimes").
- **`export CARGO_BUILD_JOBS=2`**: ten lanes building at full speed on a
  12-core, 16 GB Mac thrash it.
- **Every commit passes on its own** (fmt, clippy `-D warnings`, test), is
  small and about one thing, never amended: each must be judgeable and
  cherry-pickable alone.
- A **schema** for the result: branch, worktree, commits, proposals,
  cross_file, docs_needed (or skipped).
- **How far each finding got**, in its result: *asserted* (said so),
  *pointed* (a `file:line`), *ran* (a test or command shows it), or
  *reproduced* (in the app, or against Nix's own answer). Agents have
  reported things as fact that weren't; anything below *ran* is a lead to
  check, not a finding to act on or pass to the user.

Lanes are conservative: many "proposals" are really bugs (a call with no
timeout, an unquoted `#` in a command, versions sorted as text). Read them
all, and send the bugs back as the next wave's items rather than to the
user.

## 3. Judge every wave

After a wave, give **one fresh agent** the range (`git log A..main`) and
ask it to flag, not fix: wrong fixes, untested ones, visible changes that
aren't fixes, JSON or piped changes, faces disagreeing, risky code, bad
commit messages, a face of a change left undone ("left to …"),
comments that tell history or excuse a workaround (CLAUDE.md), and
(after hand-merges) whether both sides' intent
survived, each flag with how far it got (as above). Read-only. Its flags become a handful of follow-up commits; in
three waves none needed a revert. Never revert a whole batch for one bad
commit: fix that one.

## 4. Merge commit by commit

```sh
for c in $(git rev-list --reverse <base>..<lane-branch>); do
  git cherry-pick "$c" || break      # stop at the first conflict
done
```

- Pick lanes in an order that puts the engine before the faces.
- Resolve a conflict by **keeping both sides' intent**: usually one lane
  changed a function's shape and another its body (combine them), or one
  moved code another edited (apply the edit where it moved). When main
  already has a better version of what a commit does, `cherry-pick
  --skip` it and say why.
- Two lanes appending tests at one spot confuse git's merge (it split a
  function in half once): take main's file and add the lane's new test
  functions by name.
- `git cherry` matches commits by patch: a commit you resolved by hand
  looks new to it. Pick by position (`rev-list A..B`) instead.
- **Read every lane's left-overs before the wave counts as merged**: its
  `cross_file`, `docs_needed`, anything it skipped or was blocked on, and what its
  commits say they didn't do:

  ```sh
  git log --format='%h %s%n%b' <base>..<lane> |
    grep -inE 'left to|left alone|not done|skipped|set aside|later|flaky|for now'
  ```

  Each one is done now, goes into the next wave, or goes to the user by
  name. A wave with a left-over nobody read isn't merged: it is how a
  face of an approved change shipped missing.
- After each wave: fmt, clippy, every test, then the full
  `scripts/check.sh`.

## 5. The live garbage test needs a quiet machine

`live_store`'s garbage test compares nix-trek with `nix-store --gc
--print-dead`. Any Nix command running at the same time (a lane's `nix
develop`) holds temporary roots that only root can read, so Nix's dead
set shrinks and the test fails with hundreds of "only ours" recipes and
sources. Run the full check when no lane is running; if it fails while
one is, rerun it after, and believe only that.

## 6. Tell the user

Lead with what landed (commits, bugs fixed, speed), what was checked, and
CI. Then a **short** list of real decisions: behaviour changes that went
in that they may want back, and ideas no lane built, each in a sentence
or two they can answer without reading code. Keep the rest (cross-file
notes, skipped items) for the next wave.

Clean up after: every agent leftover, not only this run's (leaving
"those not from this run" kept 16 branches, 3 worktrees and 2 stashes for
a week). But only agents' leftovers, and only what's provably on main:

- **Candidates**: worktrees under `.claude/worktrees/`, `worktree-agent-*`
  branches, and branches a run's plan named. Anything else (the user's
  branches, worktrees elsewhere) is listed to the user, never deleted.
- **A worktree**: `git -C <it> status --porcelain` must be empty, or it
  holds unsaved work: report it. Locked means in use: remove it
  (`git worktree remove -f -f`) only when the agent that made it has
  finished.
- **A branch**: delete when `git cherry main <branch> | grep -c '^+'` is
  0 (all of it is on main) and no worktree has it checked out.
- **A stash**: drop when `git stash show -p stash@{n} | git apply -R
  --check` passes on main (main has the change); else report it.
- **A build folder**: each lane's own `CARGO_TARGET_DIR`, here and in
  the dev VM (`~/.cache/nix-trek-dev/target-*`, and any other folder a
  lane built into): delete it once its lane is done. One is 0.2–1.8 GB;
  left behind, twelve came to 11 GB in two weeks. Never the shared
  `~/.cache/nix-trek-dev/target`.

Then `git worktree prune`. Done means nothing left but what you reported.
