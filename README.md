# nix-trek

Your Nix system is a store, profiles, generations and a config, with a
dozen commands to look at each. nix-trek takes you through all of it on one
screen. What's installed, and who asked for it? What did that update
change, and what will the next one? Why is this still here? Where did my
disk go? Every answer comes with the Nix command behind it, so the trip
teaches you Nix too.

```sh
nix run github:fernando-villalba/nix-trek/v0.1.0
```

![nix-trek in 18 seconds: the whole system on one screen, why a package is still installed and every root that keeps it, and a cleanup that shows its commands before it runs](docs/demo/hero.gif)

[The full tour](docs/demo/demo.gif) (74 seconds) adds search by command,
the Nix command behind every page, and where the space went.

## Install

The latest release, without installing it:

```sh
nix run github:fernando-villalba/nix-trek/v0.1.0               # the app
nix run github:fernando-villalba/nix-trek/v0.1.0 -- status     # one screen of text
```

Kept in your profile (an older Nix calls it `nix profile install`):

```sh
nix profile add github:fernando-villalba/nix-trek/v0.1.0
```

In a NixOS or nix-darwin config:

```nix
# flake.nix
inputs.nix-trek.url = "github:fernando-villalba/nix-trek/v0.1.0";

# in a module
environment.systemPackages = [
  inputs.nix-trek.packages.${pkgs.stdenv.hostPlatform.system}.default
];
```

Each of these builds nix-trek from source the first time, which takes a
few minutes. Installing this way needs `nix-command` and flakes turned on.

nix-trek is young (0.x): if something looks wrong, or a question you have
about your system isn't answered, please
[open an issue](https://github.com/fernando-villalba/nix-trek/issues).
What changed in each release is in [CHANGELOG.md](CHANGELOG.md).

<details>
<summary><b>Download instead of building</b>, the newest commit, and a quicker build</summary>

<br>

CI builds every commit on main, for Linux (x86_64 and ARM) and
Apple-silicon Macs, and keeps the builds in a binary cache,
`nix-trek.cachix.org`. Turn it on once, as an admin, and every command
above downloads instead of building.

On NixOS or nix-darwin, in your config, then rebuild:

```nix
nix.settings.extra-substituters = [ "https://nix-trek.cachix.org" ];
nix.settings.extra-trusted-public-keys = [ "nix-trek.cachix.org-1:gznyNUBLXBUn/RR4YMUE+8zLLnS+kVDPoWKhGXFsiuI=" ];
```

Anywhere else, in `/etc/nix/nix.conf`, then restart the Nix daemon:

```
extra-substituters = https://nix-trek.cachix.org
extra-trusted-public-keys = nix-trek.cachix.org-1:gznyNUBLXBUn/RR4YMUE+8zLLnS+kVDPoWKhGXFsiuI=
```

Or, if you have cachix: `sudo cachix use nix-trek`.

A flake input that sets `inputs.nixpkgs.follows` builds against your own
nixpkgs, which the cache doesn't have, so it builds from source either way.

The newest commit on main, with whatever has landed since the release:

```sh
nix run github:fernando-villalba/nix-trek
```

On a slow machine, `nix run github:fernando-villalba/nix-trek#quick` builds
sooner (no link-time optimisation, tests skipped).

</details>

## Safe to run

nix-trek only reads. It opens Nix's database read-only and asks Nix's own
commands for the rest. The one thing that changes anything is a cleanup
(`x` in the app, `nix-trek cleanup` on the command line): it shows every
`nix` command it will run, and runs nothing until you say yes. nix-trek
never writes to the store or its database itself. See
[SECURITY.md](SECURITY.md) for exactly what a cleanup runs.

## Where it runs

| | NixOS | macOS (plain Nix or nix-darwin) | Nix on another Linux |
|---|---|---|---|
| store, sizes, roots, garbage, why, cleanup | yes | yes | yes |
| profiles' generations, compare, going back | yes | yes | yes |
| search nixpkgs | yes | yes | yes |
| system generations | yes, and how to go back to one | nix-darwin's are listed, with no command to go back | none |
| who asked for each package, the config page | yes | no | no |
| update preview | yes | no | no |
| boot menu refreshed after a cleanup | yes | none to refresh | none to refresh |
| naming running programs (`--sudo`) | yes | no: Nix doesn't name them, even to root | yes |

The flake builds for x86_64-linux, aarch64-linux and aarch64-darwin. On
macOS, Nix finds what's in use from open files only, so what an open `nix
shell` or `nix develop` only has on its `PATH` counts as garbage there.
Close those before a cleanup; nix-trek says so on macOS.

## The app

| Page | What it answers |
|---|---|
| `1` home | how the machine is doing: what's worth a look, then a picture of each page: generations and what each brought, the store, what's installed, what your config brings |
| `2` installed | what's installed, and who asked for each (on NixOS: you, or NixOS by itself) |
| `3` generations | the versions you can go back to, and what the next one would change |
| `4` space | where the disk went, and what could go |
| `5` config | what your NixOS config sets, file by file |

**What did that update change?** `d` on one generation, then `d` on
another:

![Two generations compared: the packages added, with sizes, and the services and files in /etc that changed](docs/demo/compare.gif)

**What would an update bring?** Before you make it, with what it would
download, what it adds to the disk, and which of your packages change:

![An update's preview: 115 changes, what it downloads, the disk space after cleanup, and your packages' new versions](docs/demo/preview.gif)

**Clean up with care.** Old generations, grouped by what deleting them
would lose; tick them, and see every command before anything runs:

![Old generations grouped by what deleting them loses, ticked, then the cleanup's question with its commands](docs/demo/cleanup.gif)

On any page:

| Key | Does |
|---|---|
| ⏎ | open: what the selection needs, one level down |
| `w` | why is it here |
| `f` | what removing this root would free |
| `d` | compare: `d` on a generation or store path, then `d` on another, on any page |
| `x` | clean up |
| `/` `o` | filter and sort the list |
| `s` | search your store and nixpkgs |
| `c` | the Nix commands for what you're looking at |
| `?` | explain this page, with your system's numbers |

The key bar shows only the keys that work on the selected row.

## Commands

Every view is also a command:

| Command | Answers |
|---|---|
| `nix-trek status` | how big is the store, what is garbage, is a reboot pending |
| `nix-trek installed` | what is installed, and who asked for it |
| `nix-trek find <words>` | which package is it, and how do I get it |
| `nix-trek compare 3 5` | what differs between two generations (`compare profile 3 5`: a profile's; `compare ./result firefox`: any two store paths) |
| `nix-trek preview` | what an update would change, without making it (NixOS) |
| `nix-trek cleanup` | what a cleanup would delete; asks before doing it |
| `nix-trek roots` | every GC root, and what it frees alone |
| `nix-trek together` | space several roots keep together, grouped by which roots |
| `nix-trek paths` | every store path, biggest first, and what keeps it |
| `nix-trek why <path or name>` | who asked for it, every root that keeps it, the shortest route, what uses it |
| `nix-trek needs <path or name>` | what it needs directly, and what only each dependency brings in (`--build`: to build it, and what that takes in all) |
| `nix-trek closure <path or name>` | everything it needs, at every level |
| `nix-trek impact <path or name>` | what keeps it alive, and what removing that would free |
| `nix-trek config` | what each file of your NixOS config sets |
| `nix-trek settings` | nix-trek's own settings, and where each came from |

`nix-trek --help` lists every flag: `preview --release` for the newest NixOS
release, `cleanup --older-than 30d`, `paths --garbage --top 20`, and more.

```
$ nix-trek compare 6 7
system, from 6 to 7 (current)
size with all it needs: 1.1 GiB → 1.1 GiB (+64.2 KiB)
packages
  + cowsay-quiet  16.6 KiB
      1 more it needs, 46.9 KiB
      + cowsay        3.8.4, 46.9 KiB
rebuilt at the same version: 1 package, 9.4 KiB new
  dbus
services
  ~ dbus.service
files in /etc
  ~ dbus-1
  ~ systemd/user
  ~ terminfo
```

## For scripts and agents

Every command takes `--json`. The documents are a public, versioned
contract, described in [docs/json.md](docs/json.md): sizes in bytes, times
in Unix seconds, the same words as the screen, and an explicit `limits`
list when nix-trek couldn't see something (hidden roots, a missing
database) rather than a confident wrong answer. Errors are JSON too, with
exit code 1 for "couldn't answer" and 2 for a usage error. `nix-trek
cleanup --yes` exits 1 when any of its steps fails or is stopped, and 0
when it finished or there was nothing to clean.

```sh
nix-trek status --json | jq '.store.garbage_bytes'
nix-trek roots --json | jq -r '.holders[] | select(.frees_alone_bytes > 1e9) | .description'
```

`status --json --watch` prints a new line whenever the store, the roots or
a profile changes, for a status-bar widget.

Piped, without `--json`, the output is plain tab-separated text with raw
byte counts, ready for `sort`, `awk` and `cut`.

## Settings

| Setting | Flag | Variable | Values |
|---|---|---|---|
| colour | `--color` | `NIX_TREK_COLOR` | `auto`, `always`, `never` |
| store source | `--source` | `NIX_TREK_SOURCE` | `auto`, `database`, `nix` |
| database | `--db` | `NIX_TREK_DB` | a path |
| your NixOS flake | `--flake` | `NIX_TREK_FLAKE` | `folder` or `folder#name`; empty: /etc/nixos |

A flag wins over a variable, which wins over the optional config file,
`~/.config/nix-trek/config.toml` (or under `$XDG_CONFIG_HOME`), with
`key = value` lines such as `flake = "~/nixos"`. A key it doesn't know,
or one set twice, is refused with its line number, as is a `NIX_TREK_*`
variable that isn't UTF-8 text: a usage error (exit code 2), never passed
over. `NO_COLOR` is respected. `nix-trek settings` shows where each value came
from.

## What goes over the network

Nothing, unless you ask for something that needs it:

- **Searching nixpkgs** needs a list of what's in it: 12 MB from
  channels.nixos.org, downloaded with `curl` when you ask, and offered
  again after a week. Which commands each package gives you comes from
  nix-community's nix-index-database on github.com.
- **The update preview** asks channels.nixos.org what the latest nixpkgs
  is, has Nix download it, then asks your binary cache what's ready-made
  there (`--no-cost` skips that part).
- **Reading your NixOS config** lets Nix fetch what the config needs and
  isn't on the machine yet, as a rebuild would.
- **`needs --build`** adds up what building something takes. When part of
  it isn't on the machine, it asks your binary caches how big those parts
  are (with `curl`, or Nix for a cache `curl` can't read). Nothing is
  downloaded.

## How it works

- **The store graph** comes from Nix's SQLite database, opened read-only.
  If that can't be read, nix-trek falls back to `nix path-info --all
  --json` and says it's in slow mode.
- **GC roots** come from `nix-store --gc --print-roots`, the same list gc
  uses.
- **What's garbage** follows gc's rules, `keep-derivations` and
  `keep-outputs` included. A test checks that nix-trek's garbage is
  exactly what `nix-store --gc --print-dead` lists.
- **What a root frees alone** comes from a dominator tree: removing a root
  frees a path exactly when every route to that path passes through it.

## Fast on big stores

Measured in a NixOS VM (Apple silicon, 11 cores) on a 46 GB store of
44,024 paths, whose biggest system has GNOME, Plasma, texliveFull and
Chromium in it (2026-12-21). Each figure is the median of several runs.
`scripts/bench.sh` measures the same on your store.

Against [nix-tree](https://github.com/utdemir/nix-tree) and its Rust port
[nix-tree-rs](https://github.com/Mic92/nix-tree-rs), each app opened in a
terminal until its first loaded screen. nix-trek always opens on the whole
store, so it has one time for every row.

**Time to open it**

| | nix-tree 0.7.0 | nix-tree-rs | nix-trek | vs nix-tree | vs nix-tree-rs |
|---|---|---|---|---|---|
| that system (7,408 paths, 33 GB) | 6.6 s | 0.30 s | **0.14 s** | 47× faster | 2.1× faster |
| its derivation graph (19,463 paths) | 1 min 32 s | 1.1 s | **0.14 s** | 650× faster | 7.8× faster |
| every GC root (27,720 paths) | 3 min 13 s | 1.4 s | **0.14 s** | 1,360× faster | 10× faster |

**Memory it holds while open**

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

Against Nix's own command for the same answer:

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

On a synthetic store of 100,000 paths, reading the database takes about
107 ms and the analysis about 25 ms; with everything else the app works
out at the start, history included, it takes 62 MiB at most. Listing the GC
roots is Nix's part, 25 to 300 ms depending on the platform; the app
draws before it finishes.

## FAQ

**Is it safe to run on my machine?** Yes. Everything but a cleanup only
reads, and a cleanup shows its commands and asks first.

**Why does it say some roots are hidden?** Nix doesn't tell normal users
which running program keeps a path. On Linux, `--sudo` (or "name hidden
programs" in the app's list of roots) runs `sudo nix-store --gc
--print-roots` and nothing else as root. The sizes are right either way;
only the names are missing.

**Does it work with flakes? Channels? Home Manager?** Yes to all three. It
finds a flake-based NixOS config in /etc/nixos or where `--flake` points,
and a channels one where `nixos-rebuild` would. Home Manager as a NixOS
module is read with the rest of the config; standalone Home Manager's
generations show as a profile.

**Why is its number different from `du -sh /nix/store`?** nix-trek adds up
the sizes Nix records for each path. With `auto-optimise-store`, identical
files are hard-linked and take disk space once, so the disk holds less
than the sum. nix-trek says when that's the case.

**Does it need root?** No. Two things ask for sudo, and only for the
Nix command that needs it: naming running programs (`--sudo`), and a
cleanup that deletes system generations, which belong to root. Running
the whole app with sudo works too: it says so on screen, and writes no
files while it's root.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). Every other document (the JSON
contract, the design and why it is the way it is, the roadmap) is listed
in [docs/](docs/README.md). How it's built, with AI, and what that means
for contributions: [AI.md](AI.md).

## License

[MIT](LICENSE)
