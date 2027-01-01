# nix-trek: roadmap

What nix-trek might do next, the questions still open, and the ideas we
dropped, with why. **These are ideas, not promises**: nothing here is
scheduled. What is built, and why it works the way it does, is in
[design.md](design.md).

## Open questions

- **Declared at, line level.** Origins are file level only; is line level
  feasible at all for `systemPackages`?
- **Mouse.** The app is keyboard only. Mouse capture stops the terminal's
  own text selection, which matters for copying store paths; decide with
  that trade-off in view.
- **Allocated disk size,** with hard links counted once: walk the store's
  inodes (slow on big stores), or only on request?

## Ideas

- **What removing a path itself frees, in `impact`:** `impact ripgrep`
  gives its own size and what removing every root that keeps it frees,
  which counts all else those roots hold (five profile generations: jq,
  btop and the rest). Missing is what goes with ripgrep alone: it and the
  paths every route from a root reaches through it, the dominator idea
  "frees alone" uses for roots. Design item 3 ("what it frees on its own")
  promises it. Its own labelled line in every face, checked in the VM by
  removing the path from a scratch profile and comparing `--print-dead`.
- **What's in a group, from the CLI:** `together <name>` lists the paths of
  the group a path is in, biggest first, with who keeps it (text, piped
  lines, and `members` in `--json`). Only the app opens a group today,
  so a `--dot` picture's "X and 577 more" has no command that names the
  rest. The name is read as `why` and `needs` read one: of several paths
  by that name it takes one, says which and names the others, and a
  store path or a link (`./result`) is exact (531 names repeat in the dev
  VM's store). A big box's label can then give the command, with the
  store path when its name isn't unique.
- **Which file holds each reference (`why … --precise`):** as `nix
  why-depends --precise`, each step of the route says which of its files
  mentions the next path, with the text around it ("git-p4's first line
  runs python3"): what it takes to know whether a dependency is worth
  removing. Read-only and cheap, as only the route's paths are read; only
  for paths in the store, as a path that isn't has no files here. Then
  the why page, for the selected step.
- **A package's history across generations:** added, updated, removed,
  per generation.
- **Why is something missing?** The inverse of "why is this here": what
  in the config would bring it, and why it doesn't.
- **Remote stores** as a separate closure-inspection mode ("how big is
  this before I download it?", through `--store https://cache.nixos.org`).
  `needs --build` asks the caches only about what a build's inputs lack.
- **Anything, even unbuilt** (`nixpkgs#hello`, or another host in a flake:
  `.#nixosConfigurations.server`): evaluate, then ask the caches for its
  closure, since the database only knows what's on disk; and with two,
  compare them as `d` compares two store paths (two hosts that are both
  built here compare already). The update preview does this for your own
  system.
- **Update preview beyond NixOS** (Mac, a profile, standalone Home
  Manager).
- **Search inside sets and for other machines:** libraries inside sets
  (`python3Packages.…`) and packages built for other platforms. A name
  typed as `python3Packages.x` is understood; the sets aren't searched.
- **More themes:** popular named palettes (Catppuccin, Gruvbox, Nord,
  Solarized…) as built-in files, once the four have been lived with; a
  light colour-blind one.
- **The terminal's own background to match (OSC 11),** so a window's
  padding takes the theme's colour, as Helix does: query first, put back
  exactly that on exit, suspend and panic, skip in tmux. Its pitfalls
  (Helix #15498, #15532, #15621) are why it waits.
- **Light and dark switched live** (mode 2031): the terminal says when
  the system's appearance changes, and `auto` follows it.
- **Any theme on the terminal's background** (btop's
  `theme_background = false`), for transparent terminals that want a
  theme's colours.
- **Who brings what.** A path's whole closure as a tree in which each path
  appears once, under the one dependency that alone brings it in (its
  dominator, as "adds" counts it), with what several need in a group of
  its own, so the sizes add up. It answers "what belongs to what" without
  the repeats of a full tree (below). Measure first: on a whole system
  most of a closure is shared, and the tree may come out as flat as the
  icicle did; for single packages it should have depth.
- **A package card with both closures:** what it needs to run, what it
  takes to build, and what building would leave behind, on one card. The
  build side is built (`b`, `needs --build`); what's left is the two
  together and the build-only remainder.

  ```
   ● hello 2.12.3                                       package · high confidence
     RUN    5 paths    47 MiB   hello, glibc, libgcc, libidn2, libunistring
     BUILD  350 paths           gcc-15.3.0, bash, coreutils, … bootstrap-tools
            cached ✓  downloaded, not built: none of BUILD is needed
     BUILD-ONLY  345 paths: 312 still live (used elsewhere) · 33 garbage
  ```

- **What building takes, in all, in the app:** `needs --build` ends with
  the total (what's here, what the caches would send, unpacked and as
  downloaded, and what no cache has), but the app's `b` page lists the
  inputs without it. The same total, from the same engine (`build.rs`),
  at the head of `b`, worked out after the page opens so it doesn't wait
  on the caches.
- **A profile entry's locked revision** on the installed page: it shows
  what was typed (`flake:nixpkgs`), not what that resolved to
  (`nixpkgs@a1b2c3`, 24.11).
## Dropped, and why

- **`why nixpkgs#git --depends-on nixpkgs#python3`, for what isn't
  installed.** Tried as a working version: Nix evaluated each name
  read-only, and what wasn't in the store had its references read from
  the binary caches, so nothing was downloaded. It wasn't good enough:
  about 600 lines, and slower than `nix why-depends` itself when both are
  installed (4.4 s against 2.2 s, as each name was a separate
  evaluation, about 2.3 s each, which run side by side barely sped up).
  It won only when they weren't (6 s, nothing downloaded, against 11 s
  and 130 MiB for one elixir package). Worth trying again if people ask
  for it, starting from one evaluation for both names.

- **The full dependency tree** of whatever you're looking at, drawn on a
  whole screen. A closure isn't a tree but a web: glibc hangs under
  hundreds of branches. Drawn as a tree, shared paths either repeat
  everywhere (tens of thousands of rows for one system, and sizes that no
  longer add up) or appear once with "↑ shown above" pointers, which read
  as a puzzle, as they did for every route on the why page. The needs page
  already walks the tree a level at a time (Enter goes down, the trail
  records the way), and "who brings what" (above) answers the question
  behind it.
- **A graph of every path in the store or a closure**, drawn as an image
  (as `nix-store -q --graph` and `dot` do), or any graph drawn in the app.
  Thousands of links between a few hundred paths make a tangle however
  it's laid out. Each view answers one question instead: the map shows
  where the space is, the why page's staircase why something is here, the
  needs page what it uses, and compare what changed. What is drawn is the
  sharing map, folded (`--dot`).
- **An assertion tool** (`nixcheck ./flake#host --has-binary nvim
  --service-enabled greetd`): checks that a built system contains what you
  meant, for agents and CI. Nix does it already: build the system (the
  same build a rebuild makes, mostly downloads), then `test -x
  result/sw/bin/nvim`, `test -e result/etc/systemd/system/*.wants/…`,
  `grep` in `result/etc`, in a `runCommand` under the flake's `checks` so
  `nix flake check` runs it; `nix eval` on `config.…` and NixOS's own
  `assertions` check the config without building. A tool would only add
  where things live in a build and tidier output, and the habit it stood
  for (check what was built, not what was configured) belongs in the
  config, not in another program. It can't reach runtime either: a file
  that's there but never read passes.
- **The icicle.** A path's needs drawn as an icicle, each dependency as
  wide as what only it brings in: the list beside it already says the same
  in its "adds" column, a Nix closure is mostly shared so the icicle was
  one level and a grey "+28 smaller", and its slivers said less than the
  treemap's named boxes. The needs page has the treemap.
- **A mascot.** A pixel-art panda eating a bamboo that stood for what was
  left: it read as "swallowing something green" and sat on the map. The
  map itself is the animation: each box disappears as Nix deletes it.
