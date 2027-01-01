---
name: land-a-change
description: How to take a change to nix-trek from edited code to pushed, green commit — every face covered (engine, app, CLI text, piped output, JSON, docs), tests that really test the change, scripts/check.sh, the commit format, whether it goes straight to main or on a branch for the user to see first, and watching CI. Use this whenever you're about to commit, push, merge or "ship" anything in this repo, when you've finished a fix or feature and are wrapping up, when the user says "push it", "merge it" or "go ahead", or when you're unsure whether a change is ready.
---

# Landing a change in nix-trek

nix-trek has two faces, the app and the CLI, over one engine, and people
script against its JSON. A change is done when every face says the same
thing, a test would catch it breaking, every check passes, and CI agrees.
Most slips here come from stopping one step short: a face left behind, a
test that passed for the wrong reason, a check whose failure was hidden by
a pipe. The steps below exist because each of those has happened.

## 1. Cover every face

A change to what nix-trek *says* (a number, a word, what counts) lands in
all of these, in the same commit. Layout, keys and colours are the app's
alone.

| Face | Where |
|---|---|
| engine: what counts and what it means | `crates/trek-core/src/` (computed here, never in `tui/` or `cli.rs`) |
| app | `crates/nix-trek/src/tui/` |
| CLI text | `crates/nix-trek/src/cli.rs` (the non-`plain` branch) |
| piped output | `cli.rs`, the `plain` branch: tab-separated lines |
| `--json` | `crates/trek-core/src/report.rs`; add fields freely, renaming or removing one means bumping `schema` |
| the JSON contract | `docs/json.md`: every field and piped line kind |
| why it is so | `docs/design/design.md`, same commit, written over what it replaces (no dates) |
| what people read first | `README.md`, `docs/guide.md` (pages, keys, commands, settings), `docs/faq.md`, the help pages (`tui/help.rs`), the demo (see the `record-demo` skill) when what they show changed |

Search before writing a helper: one for names, sizes, versions or
generations probably exists (`rg`). If both faces need a value, it belongs
in `trek-core`.

## 2. Tests that test the change

- Every fix or feature gets a test that **fails without it**. Check this
  once: copy the fixed files aside, put back the old ones, run the one
  test, see it fail, copy the fixed ones back:

  ```sh
  mkdir -p /tmp/fixed && cp src/a.rs src/b.rs /tmp/fixed/   # the fix's files only
  git show HEAD:src/a.rs > src/a.rs                       # the old code (keep the new test)
  nix develop -c cargo test -q <test>                     # must fail
  cp /tmp/fixed/a.rs src/a.rs; cp /tmp/fixed/b.rs src/b.rs; git diff --stat
  ```

  Keep the test itself in place while the fix is out. Don't use
  `git stash` or `git apply` for this: with several files one half can
  fail to come back, silently (`stash --keep-index` then `pop` put a staged
  hunk back twice, and a test defined twice went out). To split one file
  into commits, `git apply --cached` a patch of its hunks, and run the
  tests on the last commit as committed before pushing. A test whose
  fixture already happened to be in the right order or size passes either
  way and proves nothing.
- Engine logic: a unit test in the module. JSON: the contract test in
  `report.rs` (`has(&v, &[...])`). CLI: `cli.rs` tests, text and piped. App:
  render tests in `crates/nix-trek/src/tui/tests.rs` (`render(&mut a, w, h)`).
- Numbers that claim to match Nix: check them against Nix itself (the
  `check-against-nix` skill), not only against a fixture.
- Reading something from outside (Nix's output, a file in the store or
  anyone's folder, the internet, `--db`): give it inputs from its
  randomized test (`crate::fuzz`: `Rng::mutate` of a good input,
  `Rng::text` of its words, `safe_to_print`, `within` for time), and add
  the parser there if it has none. Keep any input that failed as a test of
  its own.
- Layout changes: look at them (the `see-the-app` skill) at 60x16, 80x24,
  100x30, 137x41 and 320x75, and in colour.

A change to code that alters behaviour gets a fresh-agent review before
it's committed: the diff and the code around it, not what you think of
it, asked to find what's wrong. It has found real problems in changes
that already passed every test.

Before calling a change safe, name the one fact it's safe because of
("this only drops entries nothing reads again") and prove that fact by
running the real code, not by reading it.

## 3. Checks

While working: `nix develop -c cargo fmt`, then
`nix develop -c cargo clippy -q --all-targets -- -D warnings` and
`nix develop -c cargo test -q`. Never chain a commit after one of these
through a pipe (`clippy … | tail && git commit`): the pipe's status is
`tail`'s, so a clippy error is committed (it happened, 2026-12-18).

Before every commit, the full run, with its exit status read on its own:

```sh
scripts/check.sh > /tmp/check.txt 2>&1; echo "exit $?"; tail -3 /tmp/check.txt
```

`--quick` leaves out the sandboxed `nix build`, which builds only
`Cargo.toml`, `Cargo.lock` and `crates/` (flake.nix keeps the docs out).
A test that reads a file outside `crates/` (`include_str!` of `docs/design/design.md`,
say) passes `cargo test` and `--quick`, and breaks that build and CI.
Read such a file at run time and skip where it isn't there, and run the
full check, not `--quick`, before pushing a new test.

On a Mac that build runs in Darwin's sandbox; Linux's is another place
(`/` isn't root's, `HOME` is `$TMPDIR/home`, the build folder is
`/build`), and only CI builds there. After a change to how tests use
folders, owners or the environment, also run
`scripts/vm.sh --no-shell nix build --no-link .#default`.

Never judge it by grepping its output for "FAILED": a compile error in a
test prints no such word, and a pipe hides the exit status. It takes a few
minutes (it runs the live-store tests here and in the dev VM), so run it in
the background, and **don't edit files while it runs**: it builds the
working tree as it goes.

The live-store tests compare nix-trek's garbage with
`nix-store --gc --print-dead` on a store other things are using. They
agree only while no other Nix command runs: a running evaluation or build
holds temporary roots that gc keeps and nix-trek can't read. A mismatch
of one `-source` path while Nix is busy is that, not a bug: rerun that
test alone, then the whole check. Running programs are roots too, and
come and go between nix-trek's reading and gc's, so the live-store
tests take turns (one test's `nix` commands were another's roots), and
`garbage_paths_match_print_garbage` only compares readings that keep the
same paths before and after. A mismatch it
still shows is real. To see what nix-trek thinks keeps such a path,
print `analysis.mask` and the holders for it from the test (a mask of
`32`, `0b100000`, is running programs).

**A test that fails sometimes is a bug until measured.** Not "load", not
"flaky": before rerunning, time or trace the part that fails and compare
it with its neighbours. `a_long_description_is_made_plain_at_once` failed
for three agents and then CI, each time put down to a busy machine; timed,
one input took 1.24 s where the others took 30-60 ms, a real 25-fold
slowdown (64d303e). The live-store race above is the one known exception,
and it shows itself by naming the path it differs by.

## 4. Main, or a branch first

- **Small, invisible or clearly asked-for changes** go straight to `main`.
- **Big or visible ones** (a new layout, a new page, changed wording across
  the app) go on a local branch. Show the user (screenshots from the
  `see-the-app` skill), and push nothing until they approve. Then squash it
  into `main` as one commit with the whole story.
- The user builds from this checkout. When they're trying a branch, tell
  them which, and don't switch branches under them: they will build the
  wrong thing. Use a separate worktree for other work meanwhile.

## 5. The commit

Commit only this change's files. Look at `git status` first: other work
may already be staged or lying in the tree (a moved folder, a script being
written), and a plain `git commit` sweeps staged work in under the wrong
message. Name the paths: `git add <paths>` then `git commit`, or
`git commit -- <paths>`. Never `git add -A` on a shared tree.

Subject `Area: imperative summary`, at most 60 characters, no full stop
(`Installed: open biggest first; names as people read them`);
`scripts/check-rules.sh` (in check.sh) fails one that isn't, so fix it
with `git commit --amend` before pushing. After a blank line: what was
wrong (as the user saw it), why, what changed, and how it was tested, with
the sizes and pages looked at. Write it for someone reading `git log` in a
year.

## 6. Push and watch CI

Push to `origin main`, then wait for **that commit's** run, by its hash. A
watcher that waits for "the latest run" never ends once another push lands:

```sh
sha=$(git rev-parse --short HEAD)
until gh run list -L 5 --json headSha,status -q ".[]|select(.headSha|startswith(\"$sha\"))|.status" | grep -q completed; do sleep 30; done
id=$(gh run list -L 5 --json headSha,databaseId -q ".[]|select(.headSha|startswith(\"$sha\"))|.databaseId" | head -1)
gh run view "$id" --json jobs -q '.jobs[]|"\(.name) \(.conclusion)"'
```

A push isn't finished until its CI has been read, here or upstream (a
nixpkgs PR's lint sat red for two days unread): `gh pr checks <n> --repo
<owner/repo>`, and read the log of every failure.

Run it in the background and wait for its notification, rather than
polling. A commit that never gets a run (pushed over, or CI skipped it)
leaves this loop waiting forever: if no run shows up within a few
minutes, stop the watcher. CI runs `check` (Linux), `live-store` and `arm-linux` (the package
built and tested on aarch64-linux) on every push, so a red run means
broken code. macOS has its own workflow (`macos.yml`): on each push to main
that changes `crates/`, `Cargo.*` or the flake, daily, and by hand: GitHub often has no Mac free, and a job that never got a runner
("not acquired by Runner" in its annotations) turns a whole run red, which
continue-on-error doesn't prevent. Watch that run too after a change that could
differ on a Mac (paths, the store's database, process handling), and say
when macOS wasn't checked (a run with no runner checked nothing).

Each job keeps cargo's downloads and compiled dependencies between runs
(`Swatinem/rust-cache`, saved only by runs on `main`). A run after
`Cargo.lock` or the toolchain changed has no cache and builds everything,
about ten minutes: slow, not stuck. The sandboxed `nix build` step can't
use that cache. It reads `nix-trek.cachix.org` instead (`cachix-action`,
pushing from `main` only, with the `CACHIX_AUTH_TOKEN` secret): a commit
that changed nothing in `Cargo.toml`, `Cargo.lock` or `crates/` downloads
the last build rather than making it again.

## 7. Tell the user

First, leave nothing running. The task list misses shells it thinks have
ended, so look at the processes: `ps -eo pid,etime,command | grep
claude/shell-snapshots`, and in the VM `scripts/vm.sh --no-shell ps -eo
pid,args` (your own command shows up too). Stop what is yours. Five wait loops once ran for four days
unseen.

Then leave nothing lying around: files are left behind as easily as
programs, and stay longer. Go through what you made for this work:
worktrees, branches, scratch scripts and their output, `/tmp` folders,
and build folders (`~/.cache/nix-trek-dev/target-*` and any other
`CARGO_TARGET_DIR`, here and in the VM: `scripts/vm.sh --no-shell du -sh
~/.cache/*`). Remove what's yours and done with; say what you kept and
why. Never `~/.cache/nix-trek` itself, which is the app's (the nixpkgs
list in it took a download), nor anything you didn't make.

When it is something for them to try, end with a checklist to try it
(`- [ ]` items, each with the command or keys to copy and what should
happen; see design-a-feature, "Show it"). Lead with what changed for them, then what was checked (and what wasn't),
the commit hashes, and CI's result. If something failed or was skipped,
say so plainly.

Say a thing is so only once you've run something that shows it: a test,
the command, the app, Nix's own answer. A claim you've only read in code,
or an agent reported, is "unproven" until then, and you say so: agents'
findings have been overstated before (see run-agent-lanes, "How far each
finding got").

## Rules that never bend

Beside CLAUDE.md's:

- Never trade speed for a smaller binary.
- Stop only the background programs you started; the user runs nix-trek
  themselves too, so don't wait on `pgrep nix-trek`.
- Never wait with `until ! pgrep -f "<text>"`: `-f` matches the waiting
  shell's own command line, so it never ends. Run the slow thing itself in
  the background and take its notification, or wait on a PID (`while kill
  -0 $pid`).
