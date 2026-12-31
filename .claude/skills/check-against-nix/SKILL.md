---
name: check-against-nix
description: How to prove a number or claim nix-trek makes is right by measuring it with Nix's own commands — garbage, roots, closure sizes, what changed between generations, what an update would add or free, what a cleanup frees — safely, in the dev VM for anything that builds or deletes, and how to clean up after. Use this whenever you add or change how nix-trek counts, sizes, estimates or compares anything, when a number looks wrong or the user questions one, when the CLI and app disagree, or before saying an estimate is accurate.
---

# Checking nix-trek against Nix

nix-trek's whole promise is that its numbers are true. Every number it
shows has a ground truth in Nix itself, and the only way to know it's
right is to compare the two on a real store. Fixtures catch regressions;
they can't tell you the model is right. Several of the biggest fixes came
from measuring: an update's "after cleanup" that said 1.3 GiB where the
truth was 954 MiB, a size line that said −43 MiB where the system grew
129 MiB.

## Where

- **Reading only** (listing, sizing, diffing): anywhere, the user's Mac
  included.
- **Anything that builds, deletes or switches**: only the dev VM, through
  `scripts/vm.sh`. Never on the user's own machines, not even to test,
  unless they ask in so many words.
- **Fetching is writing.** `nix-shell -p x`, `nix run nixpkgs#x` or `nix
  shell` for a tool you lack puts it, and what it needs, in the store:
  on the Mac that is a write (one `nix-shell -p sqlite --run true` added
  20 paths). Use what the system has (`/usr/bin/sqlite3 -readonly` for
  Nix's database; never `immutable`, which misses the newest
  registrations, kept in its WAL) or the dev shell the
  repo already has.
- **Evaluating is reading.** `nix-instantiate --eval --strict --json f.nix`
  of an expression that imports nothing writes nothing: the way to prove
  a helper that copies Nix's rules (version order, quoting a string)
  against Nix itself, on thousands of random cases at once (below).
- **From a git worktree** (`.claude/worktrees/…`), `scripts/vm.sh` can't
  start the dev shell: the worktree's `.git` names a Mac path the VM
  doesn't have. Use the main checkout's flake for the shell and a target
  folder of your own, so other lanes don't overwrite your binary:
  `cd /mnt/mac<worktree> && CARGO_TARGET_DIR=~/.cache/nix-trek-dev/target-<lane>
  nix develop /mnt/mac<main checkout> -c cargo build --release`.
- **Text with colour without a terminal:** pipe it (`--color always |
  cat`), never run a command under `script`: `cleanup` on a terminal asks,
  and a pipe makes it only show.

## Ground truths

| nix-trek says | Measure with |
|---|---|
| garbage (what gc would delete) | `nix-store --gc --print-dead` (the live-store tests demand an exact match) |
| the roots, and what keeps a path | `nix-store --gc --print-roots`; `nix why-depends <root> <path>` |
| why one path needs another (`why a --depends-on b`) | `nix why-depends a b` (the same question: whether it does, and a chain; nix-trek's is never longer) |
| size with deps (closure) | `nix path-info -rS <path>` (`-Sh` for humans) |
| a path's own size | `nix path-info -s <path>` |
| what changed between two generations | `nix store diff-closures <old> <new>` (the compare page must show everything it lists, folded where sensible, never left out) |
| what's installed in a profile | `nix profile list`, `nix-env -q` |
| what an update would download | `nix build --dry-run` on the previewed system's `.drv` |
| what an update really adds after cleanup | build it in the VM and measure (below) |
| what a cleanup frees | the dead set after removing the roots, from `--print-dead`, summed with `path-info` |

`crates/*/tests/live_*.rs` are these comparisons as tests (run by
`scripts/check.sh`). When you add a new kind of number, add a live test
beside them if Nix can answer the same question.

## A helper that copies one of Nix's rules (anywhere)

Some helpers do what Nix does: `history::compare_versions` is
`builtins.compareVersions`, `flake::string` must give a string Nix reads
back as it was. Prove them against Nix with random cases, not a few by
hand: a throwaway test writes thousands from `crate::fuzz::Rng` with the
helper's answers to the scratchpad, then one `nix-instantiate --eval
--strict --json` of a list (`map (p: builtins.compareVersions …) [ … ]`,
or the quoted strings themselves) gives Nix's, and a few lines of Python
compare. Delete the throwaway test before committing; keep any case that
differed as a unit test. Found this way (2026-12-18): Nix reads a
carriage return in a string as a line break, and takes a version part
past 2^31 as a word, not a number.

## What deleting a root would free, without deleting it (VM)

To check what removing a root (a generation, a `result` link) frees,
don't delete it: deletions can't be undone, and Nix never reuses a
generation number. Hide the root from gc instead, ask, and put it back.

**Hide the `gcroots/auto` entry first, never only the link.** Most roots
are indirect: `/nix/var/nix/gcroots/auto/<hash>` points at the link
(`~/result`, `~/.local/state/nix/profiles/profile-7-link`, and even
`/nix/var/nix/profiles/system-3-link`). When gc's root search (any
`--print-dead`, `--print-roots`, `nix-store -q --roots`) finds an auto
entry whose link is missing, the daemon *deletes the entry*. Move a
result link or a user profile's generation link away and run
`--print-dead`, and putting the link back no longer makes it a root:
its whole closure has become garbage (2026-12-18, this happened to
`~/update-unstable`; `nix-store --add-root <link> --realise <path>` and
`touch -h -d` on the link's old date put it back). So:

```sh
ls -la /nix/var/nix/gcroots/auto | grep <link name>   # its auto entry(s)
stable() { local p q; p=$(nix-store --gc --print-dead | sort)
  while q=$(nix-store --gc --print-dead | sort); [ "$p" != "$q" ]; do p=$q; done
  printf '%s\n' "$p"; }                               # until it's stable
stable > /tmp/before
sudo mkdir -p /root/held
sudo mv /nix/var/nix/gcroots/auto/<hash> /root/held/  # the auto entry first
sudo mv /nix/var/nix/profiles/system-3-link /root/held/   # and a link in a
                                                      # gcroots folder, if it is one
stable > /tmp/after
sudo mv /root/held/system-3-link /nix/var/nix/profiles/   # back, same date and owner
sudo mv /root/held/<hash> /nix/var/nix/gcroots/auto/
comm -13 /tmp/before /tmp/after                       # exactly what it frees alone
```

Sum the result with `nix path-info -s` and compare it, path for path, with
nix-trek's `frees alone`. Then check the generation list, the link and its
auto entry are as they were. Do several at once to check "together" figures.

`--print-dead` also lists stray files that aren't store paths (stale
`*.lock` files of builds that never finished, 0 bytes): leave them out by
checking they aren't valid (`nix path-info` refuses them), not by name:
`grep -v '\.lock$'` also drops real paths such as `…-Cargo.lock`.

## Measuring an estimate by doing it (VM)

For estimates (update growth, cleanup space), do the real thing in the VM
and compare:

1. Note the time: `since=$(date +%s)`.
2. Do it: build the previewed system's `.drv`, or run the cleanup.
3. Measure the store before and after with the commands above, and
   compute the exact figure the way nix-trek claims to.
4. Report all three: what nix-trek said, the measured truth, and why they
   differ (what nix-trek can't know before building, say).
5. **Clean up only what you made**, so the VM keeps the garbage and
   history that the app and the demo show:

   ```sh
   scripts/vm.sh --no-shell scripts/sweep.sh "$since"            # lists it
   scripts/vm.sh --no-shell scripts/sweep.sh "$since" --delete   # deletes it
   ```

   It deletes only paths nothing keeps that were registered at or
   after `$since`, in one `nix-store --delete` (split calls can delete nothing,
   as a path still needed by another call's paths is refused).

**Never run a full gc or `nix-collect-garbage` in the VM**, and never
delete its generations to test: the seeded garbage, generations and build
results are what the app, the tests and the demo show, and they don't come
back. Take what you made away with `sweep.sh`, nothing else.

## Things that look like bugs and aren't

- `nix why-depends a b` can show a longer chain than nix-trek's: Nix
  doesn't always pick the shortest. Check nix-trek's steps with
  `nix-store -q --references` instead.
- `--print-dead`'s count moves while any Nix command runs: commands hold
  what they use as temporary roots, which gc keeps but nix-trek can't see
  (they're the daemon's; a normal user can't read them), so nix-trek
  counts those paths as garbage. Its garbage equals `--print-dead` only
  while no other Nix command runs: an evaluation in another terminal, a
  build, `nix develop` starting. Compare sets taken at quiet moments.
- gc's "freed" figure can be below the sum of NAR sizes: the store
  hard-links identical files, and Nix reports disk space.
- A live test that differs by one `-source` path while the machine builds
  something is a race: rerun it alone.
- Nix's database is in WAL mode: the newest registrations are in
  `db.sqlite-wal`. Read it with `sqlite3 -readonly`, never `immutable`,
  which would miss them.
- The VM's `nixos-rebuild switch` exits 4 (a container can't mount
  `sys-kernel-debug`): harmless.

## Reporting

Lead with whether nix-trek is right. Give the numbers side by side, exact
bytes where it matters, and say which machine they came from. If the fix
leaves a known gap (something that can't be sized until built), say it in
the app's words too, not only to the user.
