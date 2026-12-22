# Benchmarks: fast on big stores

Measured in a NixOS VM (Apple silicon, 11 cores) on a 46 GB store of
44,024 paths, whose biggest system has GNOME, Plasma, texliveFull and
Chromium in it (2026-12-21). Each figure is the median of several runs.
`scripts/bench.sh` measures the same on your store.

## Against nix-tree and nix-tree-rs

Against [nix-tree](https://github.com/utdemir/nix-tree) and its Rust port
[nix-tree-rs](https://github.com/Mic92/nix-tree-rs), each app opened in a
terminal until its first loaded screen. nix-trek always opens on the whole
store, so it has one time for every row.

### Time to open it

| | nix-tree 0.7.0 | nix-tree-rs | nix-trek | vs nix-tree | vs nix-tree-rs |
|---|---|---|---|---|---|
| that system (7,408 paths, 33 GB) | 6.6 s | 0.30 s | **0.14 s** | 47× faster | 2.1× faster |
| its derivation graph (19,463 paths) | 1 min 32 s | 1.1 s | **0.14 s** | 650× faster | 7.8× faster |
| every GC root (27,720 paths) | 3 min 13 s | 1.4 s | **0.14 s** | 1,360× faster | 10× faster |

### Memory it holds while open

| | nix-tree 0.7.0 | nix-tree-rs | nix-trek | vs nix-tree | vs nix-tree-rs |
|---|---|---|---|---|---|
| that system | 229 MiB | **17 MiB** | 25 MiB | 9× less | 1.5× more |
| its derivation graph | 742 MiB | 53 MiB | **25 MiB** | 30× less | 2.1× less |
| every GC root | 1.0 GiB | 66 MiB | **25 MiB** | 40× less | 2.6× less |

nix-trek holds the same whatever you look at, because it holds the whole
store. All three briefly start Nix helpers while loading, which these
figures leave out.

nix-tree and nix-tree-rs work out every path's size with all it needs
before showing anything, and nix-trek works those out for what's on
screen. Made to work them all out first, its engine still finishes in
0.09 s for that system and 0.14 s for every root.

## Against Nix's own commands

Each answer timed against the Nix command that gives the same answer:

| | Nix | nix-trek | nix-trek is |
|---|---|---|---|
| what is garbage | `nix-store --gc --print-dead`: 1.5 s | **0.09 s** | 17× faster |
| every path and its size | `nix path-info --all -s`: 1.7 s | **0.12 s**, with what keeps each | 15× faster |
| a system's size with all it needs | `nix path-info -rS`: 0.73 s | **0.09 s** | 8× faster |
| why is glibc here | `nix-store -q --roots`: 0.11 s | **0.09 s**, with the route | 1.2× faster |
| what changed between two big systems | `nix store diff-closures`: 0.23 s | **0.11 s** | 2.1× faster |
| what changed between two small ones (559 paths) | `nix store diff-closures`: **0.036 s** | 0.09 s | 2.6× slower |
| search nixpkgs for a command | `nix search nixpkgs ripgrep`: 4.6 s (evaluation cached) | **0.11 s** (a list it downloads once, 12 MB) | 44× faster |

Nix wins on two small systems: nix-trek reads the whole store before it
answers anything, so every answer takes about 0.09 s here, and the app and
every command agree because they all come from one reading. It reads Nix's
database directly, read-only, and holds the graph as arrays of numbers
rather than strings, which is where the speed and the memory come from.

## On 100,000 paths

On a synthetic store of 100,000 paths, reading the database takes about
107 ms and the analysis about 25 ms; with everything else the app works
out at the start, history included, it takes 62 MiB at most. Listing the GC
roots is Nix's part, 25 to 300 ms depending on the platform; the app
draws before it finishes.
