# nix-trek: roadmap

What nix-trek might do next, the questions still open, and the ideas we
dropped, with why. **These are ideas, not promises**: nothing here is
scheduled. What is built, and why it works the way it does, is in
[design.md](design.md).

## Open questions

- **Declared at, line level.** Origins are file level only; is line level
  feasible at all for `systemPackages`?
- **Assertion tool:** `nix-trek check`, or a separate binary? With a shared
  query layer, merging is cheap; keeping it separate keeps each tool to one
  question. Decide when we start it.
- **Mouse.** The app is keyboard only. Mouse capture stops the terminal's
  own text selection, which matters for copying store paths; decide with
  that trade-off in view.
- **Allocated disk size,** with hard links counted once: walk the store's
  inodes (slow on big stores), or only on request?

## Ideas

- **Configured vs current vs booted:** three states, not two. *Configured*
  needs an evaluation; current vs booted is shown.
- **A package's history across generations:** added, updated, removed,
  per generation.
- **Why is something missing?** The inverse of "why is this here", and the
  bridge to the assertion tool.
- **Compare two hosts' closures.** Any two store paths compare; two flake
  hosts would need building or evaluating first.
- **Remote stores** as a separate closure-inspection mode ("how big is
  this before I download it?", through `--store https://cache.nixos.org`).
- **Anything, even unbuilt** (`nixpkgs#hello`): evaluate, then ask for
  its closure; the database only knows what's on disk.
- **Update preview beyond NixOS** (Mac, a profile, standalone Home
  Manager).
- **A graph export of the sharing map** (`nix-trek together --dot`).
  Parked: a drawn graph of roots and shared groups gets hard to read fast,
  and the list answers the same questions. Revisit if someone asks.
- **Search inside sets and for other machines:** libraries inside sets
  (`python3Packages.…`) and packages built for other platforms.
- **Themes:** one dark palette today, in truecolor or 256 colours.
- **Who brings what.** A path's whole closure as a tree in which each path
  appears once, under the one dependency that alone brings it in (its
  dominator, as "adds" counts it), with what several need in a group of
  its own, so the sizes add up. It answers "what belongs to what" without
  the repeats of a full tree (below). Measure first: on a whole system
  most of a closure is shared, and the tree may come out as flat as the
  icicle did; for single packages it should have depth.
- **A package card with both closures:** what it needs to run, what it
  takes to build, and what building would leave behind.

  ```
   ● hello 2.12.3                                       package · high confidence
     RUN    5 paths    47 MiB   hello, glibc, libgcc, libidn2, libunistring
     BUILD  350 paths           gcc-15.3.0, bash, coreutils, … bootstrap-tools
            cached ✓  downloaded, not built: none of BUILD is needed
     BUILD-ONLY  345 paths: 312 still live (used elsewhere) · 33 garbage
  ```

- **The installed list as columns:** each package's name, version and
  what it takes up today, then:

  | column | example |
  |---|---|
  | name, version | `nautilus 47.2` |
  | how it got here | its **origins**, a set: `environment.systemPackages` in `modules/desktop.nix`, `services.x.package` in `modules/services.nix`; or **dependency** of 3 |
  | size | `38 MiB with everything it needs` · `4 MiB alone` |
  | declared at | `modules/desktop.nix` (file level; NixOS only) |
  | profile entry | asked `flake:nixpkgs`, got `nixpkgs@a1b2c3` (24.11) |

- **A generation's parts side by side:** the generation, its link and its
  store path as three columns.
- **A palette (`:`):** ask a question from anywhere.

  ```
   : which pg_isready      → postgresql 17.10   (bin/pg_isready)
   : why zlib              → opens the why tree
   : roots ~/repos         → roots under this folder
   : size                  → store total, with the command that computes it
  ```

  `which`, the "program → package" gap, is already answered by `s`
  (finding packages), which searches commands too.

## Dropped, and why

- **The full dependency tree** of whatever you're looking at, drawn on a
  whole screen. A closure isn't a tree but a web: glibc hangs under
  hundreds of branches. Drawn as a tree, shared paths either repeat
  everywhere (tens of thousands of rows for one system, and sizes that no
  longer add up) or appear once with "↑ shown above" pointers, which read
  as a puzzle, as they did for every route on the why page. The needs page
  already walks the tree a level at a time (Enter goes down, the trail
  records the way), and "who brings what" (above) answers the question
  behind it.
- **A graph of the whole store or a closure**, drawn as an image (as
  `nix-store -q --graph` and `dot` do). Thousands of links between a few
  hundred paths make a tangle however it's laid out. Each view answers one
  question instead: the map shows where the space is, the why page's
  staircase why something is here, the needs page what it uses, and
  compare what changed.
- **The icicle.** A path's needs drawn as an icicle, each dependency as
  wide as what only it brings in: the list beside it already says the same
  in its "adds" column, a Nix closure is mostly shared so the icicle was
  one level and a grey "+28 smaller", and its slivers said less than the
  treemap's named boxes. The needs page has the treemap.
- **A mascot.** A pixel-art panda eating a bamboo that stood for what was
  left: it read as "swallowing something green" and sat on the map. The
  map itself is the animation: each box disappears as Nix deletes it.
