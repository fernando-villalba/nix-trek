# WTF, Nix

Things in Nix that are genuinely badly designed, not merely unfamiliar.

**The bar for an entry.** Being confusing the first time is not enough -
everything is. Something belongs here if a reasonable person who understood
the system would still call it a mistake. In practice that means at least one
of:

- **the name describes the wrong thing**, or the opposite thing
- **failure is silent** - the wrong outcome looks identical to the right one
- **two things do the same job** with no principle saying which to use
- **the good behaviour exists but is not the default**, with no reason given

Each entry states the counter-argument too, where there is one. The point is
to be right about this, not to vent - an entry that turns out to be a
misunderstanding should be deleted, and "I did not understand it yet" is not
an entry.

The second half of the file, **What would actually fix this**, is what the
complaints add up to: the design of two tools that would close the gaps,
rather than more complaining about them.

---

## `--print-roots` lives under `--gc` and lists what is *protected*

```sh
nix-store --gc --print-roots    # what is keeping paths alive
nix-store --gc --print-dead     # what would actually be deleted
nix-store --print-roots         # error: no operation specified
```

`--print-roots` performs no garbage collection. It is a read-only query, yet
reaching it requires `--gc`, a flag naming an action the command does not
take. Worse, the output is the **inverse** of what a command called `--gc`
implies: roots are the paths that will *survive*. It prints hundreds of lines
and reads like a deletion list; the deletion list is `--print-dead`.

**In fairness:** `nix-store` is consistently operation-then-modifiers, and all
four print modes are queries against the GC subsystem, so the grouping is
internally coherent. The failure is naming and discoverability, not structure.

---

## Nix silently ignores untracked files in a git tree

Cost a wrong deployment on 2026-11-19. Eight wallpapers were added to
`wallpapers/`, the rebuild ran, and **35 images were deployed instead of 43**.
The deletion in the same change applied; none of the additions did.

A path import inside a git repository is filtered to tracked files. Files
still showing as `??` are invisible to the build - with no warning, no error,
and a successful rebuild. The failure is indistinguishable from "the rebuild
did not work", which is exactly where you will not look.

```sh
git add -N <files>   # enough to make them visible
```

**Why it is defensible:** respecting git's view makes builds reproducible from
a clean checkout, which is the whole point. **Why it is still wrong:** the
silence. Nix knows the files are there and knows it is skipping them; a
warning would cost nothing and remove the entire failure mode.

---

## Two CLIs for the same operations, one "experimental" since 2020

| Old | New |
|---|---|
| `nix-store -qR` | `nix path-info -r` |
| `nix-build` | `nix build` |
| `nix-shell -p` | `nix shell nixpkgs#` |
| `nix-env -i` | `nix profile install` |
| `nix-collect-garbage` | `nix store gc` |

Both are installed, both appear throughout the documentation, and neither is
marked as preferred at the point of use. The new one still requires
`experimental-features = nix-command flakes` after years of being the one
everybody is told to use - so the interface everyone uses daily is officially
provisional, and every tutorial has to explain the flag before it can explain
anything else.

They are also not strict equivalents, so "just use the new one" fails at
unpredictable moments and sends you back to a command whose name you have to
know anyway - see the entry above for how far that goes.

---

## The new CLI cannot do what the old one does, and nothing says so

Worse than having two CLIs: the replacement is **incomplete**, the original is
not deprecated, and there is no list of which operations made the jump. You
find out by trying.

| Old | New |
|---|---|
| `nix-store -qR X` | `nix path-info -r X` |
| `nix-store -q --references X` | only as a JSON field of `nix path-info --json` |
| `nix-store --gc` | `nix store gc` |
| `nix-store --gc --print-dead` | **nothing** |
| `nix-store --gc --print-roots` | **nothing** |
| `nix-store --gc --print-live` | **nothing** |

`nix store gc` has exactly two options, `--dry-run` and `--max`. The dry run
answers with a count - *"8107 store paths would be deleted"* - and there is no
way to ask **which**. For that you must go back to the old command.

So the interface everyone is told to use silently drops functionality, and the
only way to discover it is to need something and find it absent.

---

## `nix-collect-garbage` and `nix-store --gc` are the same command

Without flags they do the identical thing: sweep unreferenced paths.
`nix-collect-garbage` adds exactly one capability - deleting old generations,
via `-d` or `--delete-older-than` - which `nix-store --gc` cannot do at all.

So two names cover one operation, and the only thing distinguishing them is a
flag one of them does not accept. Nothing in either name suggests which owns
generations.

---

## The readable build output exists and is not the default

```sh
nixos-rebuild switch --flake . --log-format bar-with-logs
```

`nix` ships four log formats, two of which show progress. The default is
`raw`, a flat wall of text that gives no indication of what is building or
whether anything is happening - the thing that makes beginners assume it has
hung.

A whole third-party tool, `nix-output-monitor`, exists largely to fix this,
and the fix for most purposes is a built-in flag nobody mentions.

**In fairness:** `raw` is the right default for CI and for piping to a file.
That argues for detecting a terminal, not for shipping the worst option to
everyone.

---

## "Version" and "generation" are the same thing

```sh
nix profile history          # Version 6 (2026-12-08) <- 5:
nix profile rollback --to 6  # takes the same number
ls ~/.local/state/nix/profiles/
#   profile-6-link           # on disk it is "profile-N-link"
```

The manual calls it a **generation**. `nix profile history` prints
**Version**. The links on disk are `profile-N-link`. Three names for one
thing, and nothing on screen says they are the same number. Found
2026-12-08 while reading `nix profile history` next to `--print-roots`.

---

## `nix run` guesses a program name and blames the file system

```sh
$ nix run nixpkgs#postgresql -- --version
error: unable to execute '/nix/store/...-postgresql-17.10/bin/postgresql':
       No such file or directory
```

`postgresql` sets no `meta.mainProgram`, so `nix run` falls back to
`bin/<package name>`, a file that does not exist. The error reads like a
broken package. What it should say: *"postgresql names no main program;
its bin/ has pg_isready, psql, ... - use `nix shell nixpkgs#postgresql -c
<program>`"*. Nix has the directory listing in hand when it fails.

**In fairness:** guessing `bin/<pname>` is right for most packages, and
`mainProgram` is the fix upstream. The failure is the error message.

---

## `nix search` cannot find a program, and does not say why

```sh
$ nix search nixpkgs pg_isready
error: no results for the given search term(s)!
```

Search reads package names and descriptions, never the files a package
ships, because those only exist after a build. So the single most common
question - *"which package has the command my runbook names?"* - gets a
flat "no results". The index that answers it (`nix-index`, `nix-locate`,
`comma`) is a separate community tool with its own database.

**In fairness:** a file index needs every package built or downloaded, so it
cannot come free with evaluation. The failure is that the "no results"
message gives no hint that the answer exists one tool away.

---

## nix-du: one shape, two meanings, and labels that "may or may not have a meaning"

`nix-du` (community tool, not Nix itself) draws GC roots as octagons and
groups of store paths as boxes. Three things make it close to unreadable
without its README, all found 2026-12-08:

- **The octagon changes meaning with a flag** (reported upstream as issue #32). Plain `nix-du`: octagons are
  GC roots (generations, `/run/current-system`). `nix-du --root PATH`:
  octagons are the packages directly inside PATH, drawn exactly like roots.
- **Box labels are arbitrary.** A box is every path held by the same set of
  roots; it is named after one member picked at random. A 506 MB box of the
  running system was labelled `local-cmds`, a tiny boot script. The `--help`
  says so: *"The label `foo` may or may not have a meaning."*
- **Silent scope.** Only live paths are drawn; the 41.7 GB that was dead on
  the day never appears. `{filtered out}` (everything under the size
  threshold) and `{transient}` (running programs) look like roots and are
  explained nowhere. `--min-size 500MB` on a 2 GB store drew one octagon:
  `{filtered out} (2.1 GB)`.

It also prints Graphviz source, not a picture: you pipe it into `dot`
yourself, and colour encodes size on an unlabelled scale.

**In fairness:** the author designed it to find fat GC roots, not fat
packages (issue #19), and for that one question the left column's sizes
answer it. The failure is that the drawing does not encode that intent.

---

## `nix why-depends nixpkgs#hello nixpkgs#glibc` says no, and it is wrong

Found 2026-12-08, Nix 2.31.5:

```sh
$ nix why-depends nixpkgs#hello nixpkgs#glibc
'flake:nixpkgs#hello' does not depend on 'flake:nixpkgs#glibc'

$ nix why-depends nixpkgs#hello 'nixpkgs#glibc^out'
/nix/store/rc2f…-hello-2.12.2
└───/nix/store/jjjp…-glibc-2.40-224
```

glibc is split into outputs (`out`, `bin`, `dev`, `static`, `getent`,
`debug`), each its own store path. A bare `nixpkgs#glibc` means
`meta.outputsToInstall`, which for glibc is `["bin"]`: `ldd`, `iconv`, not
the C library. hello links the library, so "does not depend" is true of
`glibc-bin` and false of glibc.

Two failures stacked:

- **The default output is chosen silently.** Nothing says "using output
  `bin`"; for a dependency query, the default meant for *installing* is the
  wrong one.
- **The message hides the path it checked.** It names `nixpkgs#glibc`, what
  you typed, not `…-glibc-2.40-224-bin`, what it tested. The one fact that
  would explain the answer is the one left out.

**In fairness:** `outputsToInstall` is the right default for `nix profile
add`, and `^out` is documented. **Why it is still wrong:** a confident
negative answer to a yes/no question, with the evidence withheld.

---

## The man page says "package" and means "anything with a store path"

```
nix why-depends - show why a package has another package in its closure
nix why-depends [option...] package dependency
```

`nix why-depends /run/current-system <path>` works: the first argument is a
whole NixOS system, reached through a symlink outside the store. Nix calls
anything that resolves to a store path an **installable**: a flake
reference, a store path, `/run/current-system`, `./result`. The synopsis
says "package", so reading it you conclude the working command is wrong.

The same idea goes by a different word in each place: *package*,
*installable*, *store path*, *derivation output*, *closure*. A newcomer
cannot tell which differences are real.

**In fairness:** the store has no package type; a NixOS system is built by a
derivation exactly like hello, so every word is a compromise, and
"installable" means nothing to a newcomer either. **Why it is still wrong:**
the synopsis is where you check what an argument may be, and it gives the
narrowest word for the broadest thing.

---

## `--print-roots` is a query that deletes things

Found 2026-12-10 while building nix-trek, Nix 2.35.4 on macOS, as a normal
user:

```sh
$ nix-store --gc --print-roots
removing stale link from '/nix/var/nix/gcroots/auto/…' to '…/result'
removing stale temporary …   (message cut off in the capture)
…
```

A second run prints none of those lines: the first one deleted them. A
command named *print* changes the system, and a tool that only wants to
read (an audit, a dashboard, nix-trek) cannot avoid it, because this is the
only command that lists every root.

It isn't only `--print-roots`. On the nix-trek VM (NixOS, Nix 2.31.5),
after `nix build nixpkgs#hello -o /tmp/x && rm /tmp/x`, each of these
printed `removing stale link` once: `nix-store --gc --print-dead` (whose
flag says "print, don't delete"), `nix-store --query --roots <path>`, and
`nix-store --gc --print-roots`. Any command that looks for roots tidies up
as it goes.

**In fairness:** the links were stale (their targets were gone), so removing
them loses nothing, and the messages go to stderr. **Why it is still
wrong:** read-only and side-effect-free should be the same thing, and the
name promises both.

---

## `nix path-info --json` has had three shapes

Found 2026-12-10, writing nix-trek's fallback parser:

| Nix | shape |
|---|---|
| before 2.19 | an array of objects, each with a `path` |
| 2.19 – 2.34 | an object keyed by full store path; invalid paths are `null` |
| 2.35, `--json-format 2` | `{"info": {<base name>: {…}}, "storeDir": …}`, references as base names |

2.35 also warns that `--json` without `--json-format` *"will become an
error in a future release"*. Every script parsing it has broken once and
will break again; nix-trek carries code for each shape.

**In fairness:** format 2 is better (versioned, no repeated store dir), and
a version field is the right fix. **Why it is still wrong:** the first two
changes came with no version field at all, so consumers had to guess the
shape from the data.

---

## `--print-dead` lists things that are not store paths

Found 2026-12-10, checking nix-trek's dead set against Nix's on macOS. Nix
listed two extra entries:

```
/nix/store/niqq855i14i27h1jq2l1q51hlwyvz2fm-fleet-uname.lock
/nix/store/x7vjchkjr9qb394di4rd19qhd91md9x4-fleet-uname-1.lock
```

They are files in `/nix/store` that were never registered: no entry in the
database, no size, no references. `--print-dead` mixes them in with real
dead paths, with nothing to tell them apart.

**In fairness:** gc does delete them, so as an answer to "what would gc
delete" the list is right. **Why it is still wrong:** "dead store paths"
and "junk in the store directory" are different things, and a count of
"dead paths" includes both.

---

## Listing generations needs write access

Found 2026-12-10 on the nix-trek VM (NixOS, Nix 2.31.5), as a normal user:

```sh
$ nix-env --list-generations --profile /nix/var/nix/profiles/system
error: opening lock file '/nix/var/nix/profiles/system.lock': Permission denied
```

The same happens for root's channels profile, and on macOS for
`/nix/var/nix/profiles/default`. Listing takes the profile's lock, and the
lock file belongs to root, so a read needs `sudo`. Two other commands list
the same generations without it: `nixos-rebuild list-generations` (NixOS
only) and `nix profile history --profile …`. But `nix profile history`
says "No changes." for every system generation, because a system isn't a
`nix profile` manifest.

**In fairness:** the lock stops a listing from seeing a half-written
generation. **Why it is still wrong:** three commands answer "what
generations do I have", one needs root to read, one only works on NixOS,
and one answers with nothing useful for the profile people ask about most.

---

# What would actually fix this

The entries above are complaints. This is what they add up to.

Two tools, not one, because the two audiences now want opposite things. A
human wants to *see* the system and build a mental model of it. An agent
wants to *assert* things about it and get a machine-readable answer. Those
used to be the same program with a `--json` flag. They are not any more: most
command-line work is increasingly done by agents, and every tool added to
this repo today - `nix-tree`, `nom`, `nh` - is a TUI that an agent cannot
read at all, and has to route around to the raw commands underneath.

## 1. The visualiser - for humans

A full-screen terminal app: a handful of views you switch between, one key
per action, and enough context on screen that the shape of the system is
visible rather than inferred from a dozen commands.

```
[1] System      current generation, closure size, booted != current drift
[2] Generations timeline, sizes, diff any two, roll back, delete
[3] Packages    installed - direct or pulled-in - size - DECLARED AT
[4] Store       browse, with each entry typed
[5] Garbage     dead paths, and roots attributed to a cause
[6] Rebuild     preview diff -> confirm -> live build tree
```

Four things nothing currently does:

- **Map a store path back to the line that declared it.** *"nautilus -
  `modules/desktop.nix:112`"*. The single biggest gap. Feasible for options
  via `definitionsWithLocations`; genuinely hard for `systemPackages`,
  because by evaluation time Nix has a list and has lost which module
  contributed each entry.
  **Correction (tested 2026-12-08):** the module is not lost.
  `options.environment.systemPackages.definitionsWithLocations` lists each
  definition's file with the packages it added, e.g. `nix-daemon.nix` ->
  `nix-2.31.5, nix-info, nix-bash-completions`; `/etc/nixos/configuration.nix`
  -> `vim`. What it does not give is the **line**. File-level DECLARED AT is
  cheap; line-level is the hard part.
- **A removability verdict instead of a route dump.** *"python3, 213 MiB,
  cannot remove - required by fish, git, gstreamer, udiskie, nixos-rebuild"*
  rather than forty lines of `why-depends` whose last hops you read by eye.
- **Typed store entries.** Nix has no type field, but it is inferable: a
  `bin/` directory means a package, a lone `.service` file means a systemd
  unit, no deriver plus a `ca` hash means data copied in.
- **GC roots attributed to a cause.** *"`~/repos/x/result` - your build
  output, pins 300 MiB"*, not a flat list where 389 of 414 entries are
  `/proc` noise.


### Gaps found while learning (2026-12-08)

Each of these cost real confusion in one session of `nix profile`,
`nix-store --gc --print-roots` and `nix-du`:

- **One model on screen, not five commands.** Everything about profiles and
  garbage is three layers, and no tool draws them together:

  ```
   generations          links (= GC roots)          /nix/store
   Version 5 rg 14 ───► profile-5-link ───────────► ...-profile ─► rg 14.1.1
   Version 6 rg 15 ───► profile-6-link ───────────► ...-profile ─► rg 15.1.0
   Version 7 (empty) ─► profile-7-link ◄── current  ...-profile
                                                    (nothing points) ─► DEAD
  ```

  `history`, `list`, `rollback`, `--print-roots`, `--query --roots`,
  `--print-dead` and `gc` each show one slice. The views should be this
  picture, with the selected item highlighted in all three columns.
- **Dead vs alive, first.** The headline on the day was "43.8 GB store,
  41.7 GB of it dead, `gc` frees it, nothing at risk". It took three commands
  and a manual sum to see; `nix-du` hides the dead part entirely.
- **Shared space, credited to someone.** nix-du credits each root only with
  what it holds alone, so a 506 MB system shared by six roots shows as 19 B,
  18 B, 35 B... The verdict needed: *"frees 52 MB alone; the 506 MB is shared
  with /run/current-system, which you cannot delete"*.
- **Reverse lookup as a first-class move.** "Why is ripgrep 15 still here?"
  was answered by `nix-store --query --roots <path>` -> `profile-6-link`, the
  generation rolled back from. Select any path, see what holds it.
- **What deleting a generation frees, before you do it.** Per generation:
  its own size, what it shares, and with whom.
- **Program -> package.** `pg_isready` -> `postgresql`, `dot` -> `graphviz`.
  Hit twice in one day.
- **Profile entries: what you asked for vs what you got.** `nix profile list`
  stores an Original URL (`flake:nixpkgs`) and a Locked one (a commit);
  `upgrade` re-resolves the Original, and a one-off `--override-flake` is not
  stored. A preview of *"upgrade would move rg 14.1.1 -> 15.1.0, from 24.11
  to today's nixpkgs"* would have made this obvious.
- **Plain units and ages.** nix-du prints `1m ago` for one month.
- **Running programs, named.** `{transient}` should say which processes.
- **"How big is the store?" has no command.** Nix has the sizes in its
  database but no total: `nix path-info --all -s | awk '{s+=$2} END {print
  s/2^30 " GiB"}'`, or `du -sh /nix/store` (slow), or `df -h /nix` (the whole
  disk). `nix path-info -Sh <path>` totals one closure only. Asked during a
  long `nix store gc`, which also shows no progress until it finishes.

### Design rules this suggests

- **A shape never changes meaning.** GC root, package and bundle of paths
  each get their own shape, in every mode.
- **Name a bundle honestly.** Biggest member plus a count
  (`glibc + 311 paths`), expandable to the full list.
- **Every number says what it counts.** "Frees alone", "shared with N
  roots", "dead", never a bare size.
- **One vocabulary.** Pick "generation" and show the on-disk link and the
  `history` number next to it.
- **No empty screens.** Size thresholds adapt to the store, so a filter
  never hides everything.
- **Show the command behind every view.** Each screen and action has a key
  (say `c`) that shows the equivalent Nix command, ready to copy:
  `w` on zlib → `nix why-depends --all /run/current-system /nix/store/…-zlib-1.3.2`;
  the store total → `nix path-info --all -s | awk '{s+=$2} END {print s/2^30 " GiB"}'`;
  stray roots → `nix-store --gc --print-roots | grep -v -e '^/proc' -e '/profiles/'`.
  Asked for 2026-12-08: "one thing I would have liked on nix-tree". Three
  reasons: the tool teaches Nix instead of hiding it; a result can be
  checked against Nix itself; and it bridges to the assertion tool, since an
  agent or a script can run the same command. Where no single command
  exists, say so ("no Nix command; this is the pipeline"), which is itself
  the WTF list made visible. Prefer the new CLI, and show the old one when
  only it can do the job (`--print-roots`, `--print-dead`).

## 2. The assertion tool - for agents and CI

Not a TUI. One question in, structured answer out. The missing primitive is
**asserting a property of a built but not yet activated configuration**:

```sh
nixcheck ./flake#pixelbook \
  --has-binary nvim \
  --service-enabled greetd \
  --option services.upower.enable=true \
  --etc-contains xdg/mimeapps.list "org.gnome.Papers"
```

That is this repo's own rule - *"`nix eval` is not proof that something
works"* - turned into a command. NixOS has VM tests for it, but they boot a
whole VM; there is nothing lightweight for *"check the thing you just
built"*.

It would have caught, before any rebuild, every real bug of 2026-11-18/19:

- the greeter with **no sessions**, because `XDG_DATA_DIRS` was unset
- **35 wallpapers deployed instead of 43**, because eight files were untracked
- the battery and power-profile widgets going silent when GNOME took `upower`
  with it
- `/etc/xdg/noctalia/config.toml` never being read by the shipped version

Every one of those was found by inspecting the built artifact by hand -
building the toplevel and then `ls`-ing into it, about fifteen times in two
days. None were found by evaluation.

## Why they are two tools and not one

They share a data layer and nothing else. The visualiser's job is to make a
shape legible; the assertion tool's job is to answer yes or no and exit
non-zero. Bolting the second onto the first produces a TUI with a `--json`
flag that nobody maintains, which is roughly where `nvd` and `nix-tree` sit
today: perfectly good for a person, invisible to everything else.


---

---

# Outside review: ChatGPT, 2026-12-08

Pasted in by the learner. Its claims are summarised here with what was
checked; unchecked ones are marked.

**What it adds that this doc lacked:**

- **Three layers of truth**, and the assertion tool owns the first two:

  ```
   evaluation   what did I configure?       options, module definitions
   artifact     what did the build produce? bin/, systemd units, /etc, files
   runtime      what happens when it runs?  services start, hardware works
  ```

  Checking that a unit exists and is enabled is not proof it starts; say
  which layer each assertion covers, never promise general correctness.
- **Position against what exists.** `nix flake check` already runs checks
  and NixOS has VM tests; the pitch is *cheap, VM-free, artifact-level*
  assertions, not "testing for NixOS". Ship them as a Nix library too, so
  they run inside `nix flake check` instead of beside it.
- **One shared introspection layer, two front ends.** It should report
  uncertainty, not verdicts: "cannot leave the current closure" and
  "removable if you change these two declarations" are different answers.
- **Removal impact estimate, not a removability verdict.** Multiple roots
  and shared dependencies make a definitive answer hard; say "estimate".
- **Typed store entries need confidence levels and an `unknown` type.** The
  heuristics (bin/ = package, lone .service = unit) are guesses.
- **Cross-version tolerance.** Old and new CLI, changing module system: the
  data layer must survive missing metadata; test on several releases.
- **Output shape for the assertion tool:** one PASS/FAIL line per check, a
  count, non-zero exit on failure, `--json` with a stable schema.

**Checked:**

- `definitionsWithLocations` for `environment.systemPackages`: confirmed on
  `nix-tutorial` (see the correction under DECLARED AT). File yes, line no.
- `nix-du` already does GC root analysis: confirmed at length today. The
  gap is meaning and attribution, not the numbers.

**Not checked:** its feature-by-difficulty table and the 8/10, 9/10 scores
(opinions); "market" claims; that nvd lives at `nix-community/nvd`.

**Its recommendation:** build both, **start with the assertion tool**:

1. artifact inspection CLI on a toplevel path (binary, file, file content,
   unit exists, closure size); no TUI
2. evaluation assertions (options, module metadata), kept separate from
   artifact ones
3. stable JSON, exit codes, flake integration, docs
4. visualiser MVP: System, Generations, Packages + provenance, Garbage + roots

Reason: the 2026-11-18/19 bugs are a ready test corpus; the visualiser has
none yet.

**Its warning:** do not build a NixOS management suite. Keep each tool to
one question:

- visualiser: *what is on my system, why is it there, what happens if I
  change it?*
- assertion tool: *does this built configuration contain what I intended?*

**Where this doc disagrees, or adds:** the learner's motive for the
visualiser is that today's tools make the model illegible to a newcomer.
That gives it a test corpus too: the confusions logged under "Gaps found
while learning". Starting with the assertion tool is the sharper product
bet; starting with a read-only "explain my store" command is the sharper
learning bet. Both are small. Decide after persona 2, when the system
profile and `nixos-rebuild` are no longer new.

Its last suggestion matches this doc's rule: study nix-tree's and nix-du's
internals, not just their screens, before writing a data layer.

---

# Prior art (checked 2026-12-08)

Stars and last push from GitHub on 2026-12-08. "Covers" is from each
project's description and this session's use, not a full review.

| tool | what it is | covers | tried here |
|---|---|---|---|
| `nh` (nix-community, 3.4k ★) | CLI wrapper for rebuilds, with diff + `nom` + confirm | view 6 Rebuild, much of view 2 | no |
| `nix-output-monitor` / `nom` (1.7k ★) | live build tree | view 6, the build part | no |
| `nix-tree` (1.1k ★) | TUI: browse a closure, sizes, why-depends | view 4 Store, partly view 3 | briefly; found the listing hard to read |
| `nix-topology` (1.0k ★) | diagrams from NixOS configs | infrastructure, not the store | no |
| `nix-du` (485 ★) | dot graph of which roots hold space | view 5, live part only | yes, at length (see the entry above) |
| `nix-inspect` (415 ★, last push 2024-12) | TUI for config options | the option side of DECLARED AT | no |
| `dix` (392 ★) | fast diff of Nix things (closures, generations) | view 2 diff | no |
| `nix-melt` (316 ★) | ranger-like `flake.lock` viewer | inputs, not the store | no |
| `nix-visualize` (211 ★, last push 2024-01) | dependency graph image of one package | one closure, static | no |
| `nix-sweep` (125 ★) | clean old generations and leftover GC roots | view 5 cleanup | no |
| `nix-btm` (22 ★) | daemon + TUI monitoring all Nix activity | build monitoring | no |
| `nvd` | diff two closures | view 2 diff | no |

## Is it worth building?

Some views have **existing tools**, which is not the same as being **done
well**: rebuild preview and live build (nh + nom), generation diffs (nvd,
dix), closure browsing (nix-tree), option browsing (nix-inspect). Only
nix-tree and nix-du have been used here, and both failed the test of making
the model legible:

- **nix-tree** shows one closure at a time, so it cannot answer "what is
  actually big" across the store (the sqlite query in `nixos-config`
  `docs/tools.md` was needed for that); the learner found its navigation and
  listing confusing. One concrete case, 2026-12-08: **`w` (why-depends) is a
  flat list of full routes**, one per line, each repeating its whole prefix
  (`profile → graphviz → pango → cairo → fontconfig → freetype → zlib`, then
  the same with one hop changed, 40+ times on screen, up to 10,000). Your
  eye has to diff each line against the one above to see where they branch.
  `nix why-depends --all` prints the same routes as a tree, shared parts
  once, which is easier to read; but then each question is another typed
  command. Neither summarises: nothing says "6 things use zlib directly;
  removing it means removing all of them".
  **For the visualiser:** invert it. Start at the selected item and list its
  **direct users** (what refers to it), each expandable upwards, collapsed by
  default, with a count of routes per branch. The direct users are what a
  removal question needs; the full routes are detail on demand.

  Mockup, from real data on `nix-tutorial` (2026-12-08; direct users from
  `nix-store --query --referrers`, kept to the system closure, self-reference
  dropped). nix-tree's `w` showed 53 routes of ~200 characters for this,
  with the deciding line, `nixos-system → shadow-4.18.0`, last:

  ```
  shadow-4.18.0                                    74 MiB with everything it needs
  can't remove: the system refers to it directly (and 8 others use it)

  ▾ used directly by 9
    ● nixos-system-…                  ← the system itself: this alone settles it
    ▸ system-path                     the systemPackages folder (sw)
    ▸ util-linux-2.41.4-bin
    ▸ shadow-4.18.0-su                shadow's own `su` output
    ▸ unit-script-nixos-activation-start
    ▸ security-wrapper-… (4)          sg, newgrp, newuidmap, newgidmap
  ```

  `→` on a line opens who uses *that*, one level at a time:

  ```
    ▾ util-linux-2.41.4-bin
        ▸ system-path
        ▸ unit-systemd-fsck-.service
        ▸ unit-save-hwclock.service
        ▸ unit-systemd-mkswap-.service
        ▸ unit-systemd-makefs-.service
        ▸ security-wrapper-mount, -umount
  ```

  Design, not computed by Nix: the verdict line, and grouping the four
  wrappers (design rule: bundles named by biggest member + count). To tune
  later.
- **nix-du**: see its entry above.

The rest are unjudged. Before calling any of them good enough to leave
alone, try it against a real question from a session.

The parts nobody does, as far as this check found: the three-layer model in
one view, **DECLARED AT**, a **removability verdict** that credits shared
space, **typed store entries**, **GC roots attributed to a cause**, and the
**assertion tool**. Those are the ones to build. Each existing tool covers
one slice with its own vocabulary, which is exactly what made learning hard.

A cheap first step that tests the idea: a read-only "explain my store"
command that prints the three-layer picture for one profile, with dead vs
alive and what each generation frees alone. If that alone makes the model
click for a newcomer, the TUI is worth it.

## Open questions

- Which views does a newcomer need first, and which only an operator?
- How far can DECLARED AT go for `environment.systemPackages`, given the list
  loses which module added each entry?
- Read from the Nix database directly, or only through `nix` commands?
- Mac (nix-darwin) and plain-Nix machines, or NixOS only?
- Rust (like nix-du, dix) or Haskell (like nix-tree, nom), or something else?

## Still to add

- What later course units teach about closures (p1-13), profiles as links
  (p1-14) and the system profile (persona 2), which this tool will draw.

## The Store and Garbage views: sizes that add up (2026-12-08)

Asked after a `nix store gc` freed 38 GiB and three tools then gave three
different sizes for what was left (nix-tree 1.2 GiB from its two roots, the
`path-info` sum 2.0 GiB, `du` 2.6 G from block rounding). Wanted:

- **The store total, and any closure's size**, from one screen.
- **Every GC root, sized, adding up to the total.** The catch: roots share
  paths, so their closure sizes do not sum (system 1.0 GiB + profile 379 MiB
  > the 1.2 GiB they hold together). A breakdown that adds up has to split
  it like this, shared space credited to no single root (the same rule as
  the removability verdict):

  ```
  store                              2.0 GiB  5,853 paths
  ├─ only system generations         …        current, system-1 (old name)
  ├─ only profile generations        …        profile-1 … profile-13
  ├─ only devbox profile             …
  ├─ only running processes          …        nix-daemon, 92 roots
  ├─ shared by 2+ roots              …        glibc, bash, …
  └─ dead (gc would free)            0
  ```

  (Shape only; the `…` were not measured.)
- **GC from inside the tool**, with a progress bar and a running count of
  paths deleted and space freed. `nix store gc` prints nothing until it is
  done (38 GiB took minutes of silence). Open question: does
  `--log-format internal-json` emit progress during a gc, or would the tool
  have to diff `nix path-info --all` as it goes?
- **Aspirational:** while the gc runs, a small ASCII animal on a toilet.
  Panda or penguin, undecided. It is, after all, a garbage collector.

## The new CLI lists a closure but cannot show its shape (2026-12-09, p1-13)

`nix path-info -r $H` prints a flat set; who pulls in whom is invisible. The only tree is the
old `nix-store -q --tree`, which repeats every already-shown node as a `[...]` line (5 paths, 9
lines), so the learner counted "more than 5". Even the tutor drew the hierarchy from memory and
got it wrong (put libgcc under hello; it hangs off glibc). A view that shows the set and the shape
together, each path once, with sizes, would have answered this in one look.
Learner's verdict on `--tree`: self-references should be omitted ("I only see benefits"). Keep the
`[...]` collapse only for real repeats (two packages sharing glibc), and label it "shown above".

## Build vs run: two closures side by side (2026-12-09, p1-13)

The learner's ask, after seeing hello's two closures: "this is what you need to build this, this
is what you need to run this". Nothing shows them together; you have to know that the same
command means a different thing on a folder (`$H`) and on its recipe (`.drv`):

| ask about | `nix path-info -r` | `nix-store -q --tree` |
|---|---|---|
| `$H`, the finished folder | 5 paths: what it needs to RUN | 9 lines |
| `hello.drv`, the recipe | 350 paths: what it needs to BUILD | 1574 lines |

A view for one package:

```
hello 2.12.3
  RUN    5 paths   47 MiB    hello, glibc, libgcc, libidn2, libunistring
  BUILD  350 paths           gcc-15.3.0, bash, coreutils, … down to bootstrap-tools
         cached? ✓ (one download, nothing below it gets built)
         after the build, BUILD minus RUN is garbage (p1-07's 38 GiB)
```

It joins three lessons nothing else joins: the closure (p1-13), the cache hit stopping the chain
(p1-12), and why gc frees so much (p1-07). Belongs in view [4] Store, per path. Show the
equivalent command under each line (the 2026-12-09 rule for every view). Watch for the name trap:
`xgcc-15.3.0-libgcc` is in RUN and looks like the compiler; label each path by role.
