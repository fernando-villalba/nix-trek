# Using nix-trek

Every page, key and command, what each answers, and how to use nix-trek
from scripts. How to install it is in [install.md](install.md); every
other document is listed in the [index](README.md).

## The pages

| Page | What it answers |
|---|---|
| `1` home | how the machine is doing: what's worth a look, then a picture of each page: generations and what each brought, the store, what's installed, what your config brings |
| `2` installed | what's installed, and who asked for each (on NixOS: you, or NixOS by itself) |
| `3` generations | the versions you can go back to, and what the next one would change |
| `4` space | where the disk went, and what could go |
| `5` config | what your NixOS config sets, file by file |

## Keys

On any page:

| Key | Does |
|---|---|
| ⏎ | open: what the selection needs, one level down |
| `w` | why is it here |
| `W` | with something marked (`d`), why that needs this: the route from it |
| `f` | what removing this root would free |
| `d` | compare: `d` on a generation or store path, then `d` on another, on any page |
| `x` | clean up |
| `/` `o` | filter and sort the list |
| `s` | search your store and nixpkgs |
| `c` | the Nix commands for what you're looking at |
| `:` | go to a page by the command line's words: `:why ripgrep`, `:needs firefox`, `:compare 6 7`, `:q`; `:theme github-light` changes the colours for now, and says the line that keeps them; `:theme ` then ↑↓ shows each theme as you move (Esc goes back, Enter keeps it) |
| `?` | explain this page, with your system's numbers |
| mouse | click a page's name to go to it; a row or a box of the map to pick it, and again to do what Enter does (open it; on Clean up, tick it); the wheel moves; in help, the `c` menu or the `:` line's suggestions, a click takes what it's on. To select text as the terminal does, hold shift (Option in iTerm2, Fn in Terminal.app) (`y` copies the picked path) |

`j` `k` `g` `G` `h` `l` and `ctrl-d` `ctrl-u` move as in vim and `less`.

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
| `nix-trek together` | space several roots keep together, grouped by which roots (`--dot`: as a graph) |
| `nix-trek paths` | every store path, biggest first, and what keeps it |
| `nix-trek why <path or name>` | who asked for it, every root that keeps it, the shortest route, what uses it |
| `nix-trek why <a> --depends-on <b>` | why `a` needs `b`: the chain of references from one to the other (`--all`: every route) |
| `nix-trek needs <path or name>` | what it needs directly, and what only each dependency brings in (`--build`: to build it, and what that takes in all; `--dot`: as a graph, with what its dependencies share) |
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
contract, described in [json.md](json.md): sizes in bytes, times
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

On a terminal, an answer taller than the screen opens in your pager
(`$PAGER`, else `less`), coloured, to scroll and search; one that fits
prints as usual. `--pager never` (or `NIX_TREK_PAGER=never`, or
`pager = "never"` in the config file) prints it whole. `cleanup`, which
asks a question after its list, and `status --watch` are never paged.

### As a graph

`together` and `needs` can print their answer as a graph in Graphviz's DOT
format, for `dot` (from Graphviz) to draw as a picture:

```sh
nix-trek together --dot | dot -Tsvg > store.svg
```

| Command | Draws |
|---|---|
| `together --dot` | the roots and the 25 biggest groups of paths they keep together |
| `together --dot --top 8` | only the 8 biggest groups |
| `together --dot --bigger-than 1G` | only the groups of 1 GiB or more |
| `together --dot --all` | every group and every root (busy on a big store) |
| `needs git --dot` | what git needs: its direct dependencies with what each adds, and the groups they share |
| `needs /run/current-system/sw --dot --top 10` | your system's packages, with their 10 biggest shared groups |
| add `--no-key` | the same picture, without the key |

![together --dot --top 8 on a test machine: profiles and build results on the left, the groups they keep together to the right, the key in the corner](demo/together-top-8.svg)

**How to read it:**
- A box of paths goes when every root its label names is deleted.
- An arrow means something in one box refers to something in the other, so
  the second stays while the first does. Arrows another route already
  implies are left out.
- The shapes are the app's (a double octagon for a profile's generations,
  an octagon for another root, a rounded box for paths that go together),
  the colours say kept, shared and garbage as on the screen, and a thicker
  border holds more. Each picture's key says this for what it draws.
- A group of four paths or fewer names them all; a bigger one names its
  biggest and counts the rest.
- In `needs`, a dependency others need too has no box of its own: the box
  it shares with them says "git uses directly: glibc".

What isn't drawn is folded into one dashed box each ("55 smaller groups",
"108 more roots", "7 more dependencies"), so the sizes still add up: in
`together` the boxes make the whole store; in `needs` the path's own size,
what each dependency adds and the groups make the path with all it needs.
The title says how many were left out.

## Settings

| Setting | Flag | Variable | Values |
|---|---|---|---|
| colour | `--color` | `NIX_TREK_COLOR` | `auto`, `always`, `never` |
| store source | `--source` | `NIX_TREK_SOURCE` | `auto`, `database`, `nix` |
| database | `--db` | `NIX_TREK_DB` | a path |
| your NixOS flake | `--flake` | `NIX_TREK_FLAKE` | `folder` or `folder#name`; empty: /etc/nixos |
| long answers in a pager | `--pager` | `NIX_TREK_PAGER` | `auto`, `never` |
| colours | `--theme` | `NIX_TREK_THEME` | `auto` or a theme's name (Themes, below), or one of yours |

A flag wins over a variable, which wins over the optional config file,
`~/.config/nix-trek/config.toml` (or under `$XDG_CONFIG_HOME`), with
`key = value` lines such as `flake = "~/nixos"`. A key it doesn't know,
or one set twice, is refused with its line number, as is a `NIX_TREK_*`
variable that isn't UTF-8 text: a usage error (exit code 2), never passed
over. `NO_COLOR` is respected. `nix-trek settings` shows where each value came
from.

### Themes

| Theme | For | |
|---|---|---|
| `auto` (the default) | either | asks the terminal its background and picks `github-dark` or `github-light` (`github-dark` when it doesn't say) |
| `github-dark`, `github-light` | dark, light | GitHub's, the highest contrast |
| `classic`, `classic-light` | dark, light | nix-trek's own, on black and on white |
| `colorblind` | dark terminals | colours that stay apart without red or green cones (Okabe and Ito's); kept and garbage are clearest here of all |
| `catppuccin-mocha`, `tokyo-night`, `dracula`, `gruvbox-dark`, `kanagawa` | dark terminals | well-loved palettes, in their own colours |
| `catppuccin-latte`, `gruvbox-light` | light terminals | the same, for light |
| `terminal` | either | the terminal's own 16 colours and background: its palette, and its transparency. Its greys are the palette's bright black, which some (Solarized) make the background's colour: there, hints and the selection fade out |

The app paints its theme's background, so any theme looks right in any
terminal; only `terminal` shows the terminal's own. The theme also
colours the CLI's text and `--dot` pictures. A see-through terminal stays
see-through only in `terminal`: the others paint over it. In Ghostty, the window's
edge outside the cells keeps the terminal's colour; `window-padding-color
= extend` in Ghostty's config makes it match. No colour at all isn't a theme but the colour
setting: `--color never` (or `NO_COLOR`), which draws states as fills
and the selection reversed.

To make your own, copy one from
[`crates/nix-trek/themes/`](../crates/nix-trek/themes) to
`~/.config/nix-trek/themes/mine.toml`, change its colours, and use
`theme = "mine"`. Each line is a colour, `"#rrggbb"` (with the 256-colour
one to use without true colour after it, if you want to choose it) or one
of the terminal's 16 by name (`"green"`, `"bright-black"`); every colour
must be there, and a mistake is refused with its line number. Give it a
name of its own: a built-in theme's name means the built-in one. A theme
that can't be found or read stops only a command that draws colours:
`--json`, piped output and `--color never` go on without it.

## What goes over the network

Nothing, unless you ask for something that needs it:

- **Searching nixpkgs** needs a list of what's in it: 12 MB from
  channels.nixos.org, downloaded with `curl` the first time you search
  (`s` or `nix-trek find`), or with `u`; a newer one is offered after a
  week, and got only when you say so. Which commands each package gives you comes from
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
