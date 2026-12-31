# JSON output

Every command but `--help` takes `--json`. The documents are a public
contract for scripts, agents and desktop widgets. `--version --json` is
the header alone: `{"schema": 1, "nix_trek_version": "0.1.0",
"generated_at": 1796899696}`.

## The rules

- **Every document has `"schema": 1`.** New fields may appear at any time.
  Renaming or removing a field means `schema: 2`. Every document (not an
  error) also has `nix_trek_version`, and `generated_at`: when it was made,
  in Unix seconds. Some examples below leave those two out.
- **Raw numbers.** Sizes in bytes, times in Unix seconds. Format them
  yourself; nix-trek never sends `"1.2 GiB"`.
- **The same words as the screen.** `frees_alone_bytes`, `garbage_bytes`,
  `held_elsewhere`.
- **Uncertainty is data.** `"estimate": true`, `"attribution": "inferred"`,
  `limits` explaining what nix-trek could not see.
- **Errors are JSON too** when `--json` is set, usage errors included:
  `{"schema": 1, "error": {"kind": "not_found", "message": "…"}}`, in that
  order: `schema` first, and in `error`, `kind` and `message` before any
  fields a kind adds (such as `ambiguous`'s `candidates`). Kinds:
  `usage`, `load`, `roots_unavailable`, `not_found`, `ambiguous`,
  `not_a_dependency`, `no_recipe`, `no_config`, `config`, `check` and `preview` (looking for an update),
  `download`, `other_store` (`cleanup` of a database that isn't the one of the
  store Nix uses, such as a copy given with `--db`).
- **No confident wrong answers.** If the GC roots can't be read, `roots`,
  `together`, `paths`, `why`, `impact`, `installed`, `compare` (of two generations) and `cleanup` fail with
  `roots_unavailable` instead of reporting the whole store as garbage;
  `status` still prints (its sizes are right) with a `roots_unavailable`
  warning, a message on stderr, and exit code 1. `needs` and `closure`
  don't use the roots, and `find` only can't say which packages are `here`
  (`null`, and a message on stderr): they answer, with exit code 0.

| Exit code | Meaning |
|---|---|
| 0 | answered; for `cleanup`, also: it ran to the end, there was nothing to clean, or it deleted nothing because you said no or there was nobody to ask (without `--yes`; stderr says so) |
| 1 | could not answer: an error of any kind but `usage`; also `status` without the GC roots (it still prints), and a cleanup that didn't finish: a step failed (a link it couldn't remove, generations Nix couldn't delete, the boot menu, the garbage collection) or you stopped it; stderr says what was done before that |
| 2 | usage error: an unknown command or option (its `message` names the closest one when one is a letter or two off: "did you mean `installed`?"), a bad flag or setting, a blank word given as a path, name or search (`why ""`, `find " "`), one thing twice to `compare` (a generation, or two names of one path), a config file line it can't take (an unknown key, a key set twice, or a value the setting doesn't take: the file and the line are named), or a `NIX_TREK_*` variable that isn't UTF-8 text |

## `nix-trek status --json`

The store at a glance. `breakdown` partitions the store: its `bytes` always
add up to `store.bytes`.

```json
{
  "schema": 1,
  "nix_trek_version": "0.1.0",
  "generated_at": 1796863211,
  "system": {
    "os": "linux", "nixos": true, "nix_version": "2.31.5",
    "nix_command_enabled": true, "flakes_enabled": true,
    "keep_derivations": true, "keep_outputs": false, "auto_optimise_store": false, "store_optimised": false,
    "is_root": false,
    "current_system": "/nix/store/w27g…-nixos-system-nix-trek-…",
    "booted_system": "/nix/store/sd5q…-nixos-system-nix-trek-…",
    "reboot_pending": false,
    "boot": {"path": "/boot", "free_bytes": 402653184, "kernel_bytes": 52428800}
  },
  "provenance": {
    "store_source": "database", "fallback_reason": null,
    "store_read_at": 1796863211, "roots_read_at": 1796863211,
    "roots_elevated": false
  },
  "store": {
    "paths": 5301, "bytes": 5050053016,
    "live_paths": 4431, "live_bytes": 4069401144,
    "garbage_paths": 870, "garbage_bytes": 980651872,
    "shared_paths": 981, "shared_bytes": 698817776
  },
  "breakdown": [
    {"bucket": "only", "category": "system_generations", "label": "system generations",
     "bytes": 910201376, "paths": 2582, "roots": 5},
    {"bucket": "shared", "label": "shared by 2+ kinds of root", "bytes": 698817776, "paths": 981},
    {"bucket": "garbage", "label": "garbage", "bytes": 980651872, "paths": 870, "freed_by": "a cleanup"}
  ],
  "system_generation": {"current": 3, "booted": 2, "profile": 3, "release": "NixOS 25.11", "reboot_pending": false, "switched_since_boot": true},
  "roots": {"total": 133, "hidden": 118, "unresolved": 0},
  "warnings": [
    {"kind": "gc_available", "bytes": 980651872, "paths": 870}
  ],
  "limits": [
    {"kind": "hidden_roots", "count": 118,
     "fix": "--sudo names them (only Nix's list of roots is read with sudo)"}
  ],
  "commands": [ {"command": "nix-store --gc --print-dead", "…": "as in impact"} ]
}
```

| Field | Meaning |
|---|---|
| `store.live_*` | kept alive by at least one GC root |
| `store.garbage_*` | nothing keeps it: `nix-store --gc` would delete it. Follows gc's own rules, including `keep-derivations` and `keep-outputs`, read the way the Nix daemon sees them (your own `nix.conf` and `NIX_CONFIG` change what the daemon's gc keeps only if you're one of its `trusted-users`) |
| `store.shared_*` | kept by two or more *kinds* of root (say, a system generation and a profile) |
| `breakdown[].bucket` | `only` (one kind of root; see `category`), `shared`, or `garbage` |
| `breakdown[].category` | `system_generations`, `profile_generations`, `channels`, `build_results`, `dev_shells`, `running_programs`, `other` |
| `breakdown[].freed_by` | every bucket has one: what lets that space go, in words, such as "the programs stopping: a reboot does it" for `running_programs`, "a cleanup" for `garbage`, "every kind of root that keeps it going" for `shared` |
| `system_generation` | NixOS only, absent elsewhere: generation numbers of `/run/current-system` and `/run/booted-system`, and `profile`: the one the system profile points to, which NixOS starts at the next restart (not `current` after `nixos-rebuild boot`; `null` when the profile can't be read). `release`: the running NixOS release, "NixOS 25.11", from the system's name (`null` if the name doesn't say). `switched_since_boot`: they differ (true after any `nixos-rebuild switch`). `reboot_pending`: their kernel, initrd, kernel modules or kernel parameters differ, so only a reboot applies the change |
| `system.nix_command_enabled` | your Nix settings allow the `nix` command; when `false`, every `nix …` command nix-trek shows carries `--extra-experimental-features` |
| `system.keep_derivations`, `keep_outputs` | gc's settings, as the Nix daemon sees them (see `store.garbage_*`) |
| `system.current_system`, `booted_system` | the store paths `/run/current-system` and `/run/booted-system` point to (NixOS; nix-darwin has the first); `null` when there is none |
| `system.is_root` | nix-trek runs as root |
| `system.flakes_enabled` | your Nix settings allow flakes (always so on Determinate Nix, where they aren't experimental); without, `nixpkgs#hello` is refused, so the commands shown use other forms |
| `system.reboot_pending` | part of the running system only applies after a reboot (as `system_generation.reboot_pending`) |
| `system.notes` | what nix-trek couldn't read of Nix's settings, in words, such as a `nix` command that didn't answer within 15 s (left out when empty); each is a `settings_unread` limit too |
| `system.boot` | the boot partition, when it has one of its own (NixOS): `free_bytes`, and `kernel_bytes`, what a new kernel and initrd take; with GRUB, `unused` (left out when empty): the kernels and initrds in /boot/kernels that no generation, profile of the system's, specialisation or running system starts with, and `unused_bytes`, what they take; otherwise `null` |
| `provenance.store_source` | `database` (Nix's database, read-only) or `nix_command` (`nix path-info`, slower); `fallback_reason` says why it isn't the database when it was meant to be |
| `roots.hidden` | roots held by running programs that Nix hides from normal users (`{censored}`). They still count; `--sudo` names them on Linux (on macOS Nix doesn't, even to root, and `limits` says so) |
| `provenance.*_read_at` | when each source was read. Sources are read in parallel, not atomically; running-program roots go stale fastest |
| `provenance.roots_elevated` | Nix's list of roots was read with sudo (`--sudo`), so running programs are named where Nix allows it |
| `warnings[].kind` | `roots_unavailable` (the store's size is right; every kept/garbage number is not), `gc_available`, `reboot_pending` |
| `limits[].kind` | `hidden_roots`, `slow_mode` (database unusable, read through `nix`), `nix_command_disabled`, `hard_links` (sizes overstate disk use), `no_derivation_outputs`, `settings_unread` |
| `warnings[]`, `limits[]`, beside `kind` | `roots_unavailable`: `error`; `gc_available`: `bytes`, `paths`; `reboot_pending`: `current`, `booted` (generation numbers, `null` when unknown); `hidden_roots`: `count`, `fix`; `slow_mode`: `reason`; `nix_command_disabled`: `fix`; `hard_links`, `no_derivation_outputs`, `settings_unread`: `detail` |
| `commands` | Nix's own commands that check these numbers, as the text prints them (each as in `impact`): with garbage, `nix-store --gc --print-dead`; empty without |

**Sizes are Nix's own** (`narSize`): the size of each path's contents. In
an optimised store (`auto-optimise-store`, `nix store optimise` or NixOS's
`nix.optimise.automatic`; `store_optimised` says files in it already are),
identical files are hard-linked between paths, so real disk use is lower; a
`hard_links` limit says so.

### `--watch`

`nix-trek status --json --watch` prints one document per line (NDJSON): one
now, then another whenever the store, the GC roots or a profile changes.
Nothing is printed while nothing changes. Made for desktop widgets: run it
once, read lines as they come.

Programs starting and stopping don't count as a change: their roots are
read again with the next line. A reading that fails prints an error line
(`{"schema": 1, "error": …}`), or a document with a `roots_unavailable`
warning and, as `status` does, why on stderr; and watching goes on: it is
read again by itself after 5 s, then
less often, up to once a minute, until it works. A retry that fails the same
way prints nothing new.

Without `--json`, `--watch` prints the text (piped: the lines below, in
*Plain text*), and a line of `─` after each reading; a reading without the
GC roots says why on stderr there too.

## `nix-trek roots --json`

Every GC root, grouped by the store path it keeps alive and its
category: a holder's `links` all share one `category`. Two categories of
link to one path (a profile's generation and a `./result`) are two
holders, each with `held_elsewhere` and nothing freed alone, each naming
the other in `also`.

```json
{
  "schema": 1,
  "provenance": {"…": "as in status"},
  "holders": [
    {
      "target": "/nix/store/w27g…-nixos-system-nix-trek-…",
      "name": "nixos-system-nix-trek-lxc-25.11.12484.b6018f87da91",
      "category": "system_generations",
      "description": "system, generation 3 (current system)",
      "frees_alone_bytes": 137363456, "frees_alone_paths": 67,
      "recipes_bytes": 2310000, "recipes_paths": 312,
      "closure_bytes": 1181116006, "closure_paths": 555, "with_others_bytes": 1043752550,
      "held_elsewhere": false, "frees_nothing": null,
      "also": [],
      "links": [
        {"link": "/nix/var/nix/profiles/system-3-link", "target": "/nix/store/w27g…",
         "kind": "system_generation", "generation": 3,
         "attribution": "known", "current": true, "hidden": false},
        {"link": "/run/current-system", "target": "/nix/store/w27g…",
         "kind": "current_system", "attribution": "known", "current": true, "hidden": false}
      ]
    }
  ],
  "unresolved": [],
  "limits": [],
  "commands": [ {"command": "nix-store --gc --print-roots", "…": "as in impact"} ]
}
```

| Field | Meaning |
|---|---|
| `frees_alone_*` | what gc could delete if **every** link in `links` were removed. Removing only some of them frees nothing |
| `recipes_bytes` | of `frees_alone_bytes`, what isn't in its closure: the recipes (`.drv`) it was built from, which gc keeps with it, and with `keep-outputs` what they were built from. So `frees_alone_bytes` can be more than `closure_bytes`, but never by more than this |
| `recipes_paths` | how many of `frees_alone_paths` are recipes (`.drv` files): the app's "36 paths, 1,601 recipes" |
| `closure_*` | the target plus everything it refers to |
| `unresolved` | roots whose target isn't in the store: a running program's (`running_program`) is something Nix is building or fetching right now; any other is a stale link |
| `with_others_bytes` | of `closure_bytes`, what other roots keep too, so removing this one doesn't free it |
| `held_elsewhere` | another root also keeps the target, so these links free nothing |
| `frees_nothing` | with `held_elsewhere`, why, in the words the app and the text use: `frees nothing: the system generations keep it too`, `frees nothing alone: another root points at it too`; `null` when it frees something |
| `also` | the other holders at the same `target`, of other kinds: `{"category": "build_results", "description": "build result ~/result"}`. While one stands, removing this one frees nothing; what removing them all frees is their group in `together`. Empty when it is the only one |
| `links[].kind` | `system_generation`, `current_system`, `booted_system`, `profile_generation`, `channels_generation`, `home_manager_generation`, `current_home` (Home Manager's own root for the generation in use), `build_result`, `dev_shell`, `running_program`, `nix_cache`, `other` |
| `links[].generation`, `links[].profile` | for a generation's link: its number, and for a profile's or channels' generation, which profile, in words: `your profile`, `root's channels`, `default (system-wide)`, or its folder (`~/dev/profile`) |
| `description` | the holder in a few words: its kind, generation numbers, and `(current system)`, `(running)` or `(starts next)` for a system generation that is |
| `links[].attribution` | `known` (Nix's naming says so), `inferred` (guessed from the name: `result`, `.direnv`), `unknown` |
| `links[].process` | for running programs, when it can be read (Linux, `--sudo`) |

`holders` is sorted by `frees_alone_bytes`, biggest first.

## `nix-trek impact <path|name> --json`

What keeps one store path alive, and what removing that would free. The
argument can be a store path, a path inside one, a symlink into the store
(`./result`, `/run/current-system`) or a package name (`python3`,
`python3-3.13.12`).

```json
{
  "schema": 1,
  "path": "/nix/store/f5gq…-python3-3.13.12",
  "name": "python3-3.13.12",
  "size_bytes": 115343360,
  "closure_bytes": 199229440, "closure_paths": 22,
  "came_from": {"kind": "cache", "cache": "cache.nixos.org"},
  "nix_name": null, "what_it_is": null, "added": 1796000000, "biggest_inside": [],
  "garbage": false,
  "held_by": [ { "description": "system, generation 3 (current system)", "…": "a holder, as in roots" } ],
  "direct_users": [
    {"path": "/nix/store/…-git-2.51.2", "name": "git-2.51.2", "size_bytes": 56540160, "kept_by": ["system_generations"]},
    {"path": "/nix/store/…-git-2.50.1", "name": "git-2.50.1", "size_bytes": 55836672, "kept_by": []},
    {"path": "/nix/store/…-python3-3.13.12-env", "name": "python3-3.13.12-env", "size_bytes": 1048576, "kept_by": []},
    {"path": "/nix/store/…-meson-1.9.1", "name": "meson-1.9.1", "size_bytes": 12582912, "kept_by": []}
  ],
  "garbage_direct_users": 3,
  "frees_if_holders_removed_bytes": 910201376,
  "frees_if_holders_removed_paths": 2582,
  "running_system": "uses",
  "estimate": true,
  "estimate_note": "an estimate of what a cleanup frees: removing it from your NixOS config and rebuilding can differ",
  "commands": [
    {"command": "nix-store --query --roots /nix/store/f5gq…",
     "note": "nix-store is Nix's older command set, still current: the newer `nix` has no equivalent",
     "what": "Lists the GC roots that keep this path alive, directly or through other paths.",
     "parts": [{"part": "--query --roots", "meaning": "which roots reach this path through references"}],
     "differs": "Without root, roots held by running programs show as `{censored}`.",
     "changes": "deletes root links whose target no longer exists (a `result` you removed, say)",
     "needs_root": false}
  ]
}
```

`came_from.kind` is `cache` (signed by the one named), `built` (on this
machine), `files` (put in the store as they are) or `copied` (unsigned, and
not from here: what came with an installer or a machine image, say).
`came_from` is `null` for a recipe (`.drv`): Nix writes those itself, so
how it got here says nothing.

`nix_name` is the name Nix gives it when nix-trek shows a better one in
`name` (`null` otherwise). `what_it_is` says what it is when its name
doesn't: `a recipe, not the program`, `the recipes for every package`,
`a folder Nix copied into the store to build from: a flake you built or
ran, or one of its inputs`. `nixpkgs`, as in `why`: what nixpkgs says
it is, absent without the list. `added` is when it came into the store.
`biggest_inside`, for files put in the store as they were (a project's
code, a download), is what fills them: `[name, bytes]`, biggest first,
five at most.

Each entry in `commands` is what the TUI's `c` dialog shows: `command`
(null when Nix has nothing close), `note`, `what` (one sentence), `parts`
(the pieces worth explaining), `differs` (where its answer differs from
nix-trek's, or null), `changes` (what running it changes besides printing,
or null when it only reads) and `needs_root`.

`direct_users` lists every path that refers to this one, kept ones first,
as in `why`: it includes garbage users, last; `garbage_direct_users`
counts them.

`running_system` is how the system running now keeps it: `uses` (it's
part of it), `made_from` (something in it was made from this: a recipe, or
with `keep-outputs` what built it), or `null` when the running system
doesn't keep it (and off NixOS). Either way, removing roots won't free it
while that system runs.

`frees_if_holders_removed_*` is **GC impact only**: what gc could delete
from the store as it is now. Removing a package from your configuration and
rebuilding can differ, because something else in the new system may still
use it. That's why `estimate` is `true`. `estimate_note` says so as the text
does, worded for the machine: "your NixOS config", "your nix-darwin config",
or, with neither, "your profile".

Asked about by name, `impact`, `why`, `needs` and `closure` (and their
`--build`) take the one meant (what's installed by that name, else the
one alive) and say how: `resolved_from` is the name asked, and
`alternatives` everything else it matches (`path`, `name`, `size_bytes`;
kept ones and then the biggest first; recipes too). Asked about by a
path, or a link into the store, `resolved_from` is `null` and
`alternatives` empty. Without `--json`, stderr names the alternatives,
recipes aside.

A name that matches several paths, none of them uniquely alive, is an
error of kind `ambiguous`. Its `candidates` are every path it matches, kept
ones and then the biggest first; the `message` shows the first ten:

```json
{"schema": 1, "error": {"kind": "ambiguous", "message": "`zlib` matches 2 store paths; give the full path:\n  …",
  "candidates": ["/nix/store/…-zlib-1.3.1", "/nix/store/…-zlib-1.3.1"]}}
```

## `nix-trek why <path|name> [--all] --json`, `nix-trek why <a> --depends-on <b> [--all] --json`

Why a path is on the system: who asked for it, every root that keeps it, the shortest route
from one of them, and what uses it directly. With `--all`, every route from
that root too (`all_routes`): what every route passes through, and what holds that.

With `--depends-on`, why one path needs another, as `nix why-depends a b`
asks: the document is about `b` (`path`), and `from` is `a`, where its
routes start. `shortest_route` is then the chain of references from `a`
to `b` and `route_from` is `null`, as no root starts it; `all_routes`
(with `--all`) counts the routes from `a`, its `heading` naming it ("all
3 routes from systemd-258.7 pass through …"); `commands` is Nix's same
question, `nix why-depends a b` (`--all` with it). What keeps `b`
(`kept_by` and the layout fields) is as without it. A name `b` means
one of the paths `a` needs (of two versions, the one it uses), so
`resolved_from` and `alternatives` are of those; a name nothing `a` needs
has is looked for anywhere. `--depends-on b`
with no `a` is `why b`, `from` `null`. When `a` doesn't need `b` at any
depth, it fails with `not_a_dependency` (exit code 1; Nix's own says so
and exits 0), its message saying when it's the other way round; `a` and
`b` the same path is a `usage` error.

```json
{
  "schema": 1, "nix_trek_version": "0.1.0", "generated_at": 1796899696,
  "path": "/nix/store/5zq1…-zlib-1.3.2", "name": "zlib-1.3.2", "size_bytes": 147080,
  "from": null, "through": null,
  "garbage": false,
  "who_asked": {"says": "NixOS brings it by itself", "origin": {"kind": "nixos", "module": "config/system-path"}},
  "nixpkgs": {"text": "Lossless data-compression library", "channel": "nixos-25.11", "match": "exact", "version": "1.3.2", "attr": "zlib"},
  "kept_by": [ { "description": "system, generation 6 (current system)", "…": "a holder, as in roots" } ],
  "held_directly_by": { "description": "zlib-1.3.2 (in use)", "…": "a holder, or null" },
  "route_from": { "description": "system, generation 6 (current system)", "…": "a holder, or null when garbage" },
  "itself_heading": null, "no_other_root": null,
  "others": [0], "others_heading": "kept alive by 1 root",
  "running_heading": "a running program is using it too",
  "shortest_route": [
    {"path": "/nix/store/7ylb…-nixos-system-…", "name": "nixos-system-…", "size_bytes": 16076},
    {"path": "/nix/store/…-systemd-258.7", "name": "systemd-258.7", "size_bytes": 34000000},
    {"path": "/nix/store/5zq1…-zlib-1.3.2", "name": "zlib-1.3.2", "size_bytes": 147080}
  ],
  "direct_users": [ {"path": "/nix/store/…-python3-3.13.12", "name": "python3-3.13.12", "size_bytes": 120000000, "kept_by": ["system_generations", "profile_generations"]} ],
  "garbage_direct_users": 0,
  "commands": [ {"command": "nix why-depends /nix/store/7ylb… /nix/store/5zq1…", "…": "as in impact"} ]
}
```

`direct_users` lists every path that refers to this one, kept ones first;
the last `garbage_direct_users` of them are garbage; `impact` lists them
the same way. Each user's `kept_by` is the kinds of root that keep it, as in
`paths` (empty for garbage): its state, which the app and the text colour
its ● by, and the text names in words after it ("garbage", or the kinds). `kept_by` lists current generations first. `route_from` prefers a current
generation, then any root except a running program, then a running
program; the route is the shortest from that kind of root. It follows gc's
graph, so with `keep-derivations` a route can pass through a `.drv`.

How the app and the text lay out what keeps it, decided once for both:
`itself_heading` is the heading `held_directly_by` goes under first ("it
is a root itself", or "a running program is using it" when nothing else
keeps it), `null` when it doesn't go first; `no_other_root` ("no other
root needs it") is said under it when no other root needs the path.
`others` are the roots listed after it, as indexes into `kept_by` (all
but `held_directly_by`), under `others_heading` ("also needed by 3
roots" after a root itself, else "kept alive by 3 roots"; the text adds
"directly or through other paths"), `null` when there are none. A
running program at the path that the others keep anyway goes last,
under `running_heading` ("a running program is using it too"): quitting
it wouldn't let the path go.

`who_asked` is who asked for it, when it is one of the installed
packages' paths (as `installed` gives them) and that's known: `says` in
words ("you asked for it, in hosts/laptop.nix", "programs.git.enable
brings it: you set that in configuration.nix", "NixOS brings it by
itself"), and `origin` as in `installed`. It knows what an earlier
`installed --config` (or the app) read of your config; else only what
profiles and NixOS say. `null` otherwise.

`through`, with `--depends-on`, is the answer in words, as the text and
the app put it first: "systemd-258.7 needs it through libssh2-1.11.1"
(the step that refers to it), or "… refers to it directly"; `null`
without it.

`from`, with `--depends-on`, is the path the routes start from, as
`shortest_route`'s steps are given (`path`, `name`, `size_bytes`), and
the name it was asked by (`resolved_from`, `alternatives`, as for
`path`), and `called`, what nix-trek calls it in its words (the heading,
`through`, every route's `heading`): a generation as "system 7" ("system
7–8" for two at one path), any other path by its name; `null` without it:

```json
"from": {"path": "/nix/store/f99j…-systemd-258.7", "name": "systemd-258.7", "size_bytes": 72745536,
         "resolved_from": "systemd", "alternatives": [], "called": "systemd-258.7"}
```

`nixpkgs` is what nixpkgs says the path is, from the list of nixpkgs
once it's been downloaded (by the first search, the app's `u`, or
`nix-trek find --update`; nothing else downloads it); absent without the list, or when nothing in it matches. `text`
in nixpkgs' words; `channel`, which nixpkgs the list describes;
`match`, `exact` for the package of the same name and version (an
output, `-man`, is its package's) or `name` for the same name at
another version, the newest the list has, which is `version`; `attr`,
the package it was said of (of several, the one by itself: `ghc`, not
`haskellPackages.ghc`). A path with no version in its name (a source, a
hook) isn't matched.

`all_routes` is `null` unless `--all` is given, or when references don't
lead from the route's root to the path (a recipe kept by gc). With
`--all`, when there's no more than the shortest route to show,
`all_routes_note` says why: "it's the only route", or "references don't
lead here: it's kept through its recipe"; otherwise it is `null`. Like
`nix why-depends --all`, it follows references only:

```json
"all_routes": {
  "count": 10,
  "count_capped": false,
  "heading": "all 10 routes from the root pass through system-path",
  "via": "10 routes, through the 7 paths below",
  "held_heading": "7 paths hold system-path",
  "ending": [ {"name": "system-path", "…": "as in shortest_route"}, {"name": "texlive-2025-env"}, {"name": "dvisvgm-3.2.2"} ],
  "held_by": [
    {"path": "/nix/store/…-dbus-1", "name": "dbus-1", "size_bytes": 38605,
     "routes": 3, "routes_words": "3 routes", "within": null, "twin_hash": null, "root": null, "kept_by": ["system_generations"]},
    {"name": "set-environment", "routes": 2, "…": ""},
    {"name": "X-Restart-Triggers-polkit", "routes": 1, "…": ""},
    {"name": "etc", "routes": 1, "…": ""},
    {"name": "etc-pam-environment", "routes": 1, "…": ""},
    {"name": "nixos-system-nixos-25.11.19700101.dirty", "routes": 1,
     "root": "your bench, generation 2 (current profile)", "…": ""},
    {"name": "unit-accounts-daemon.service", "routes": 1, "…": ""}
  ]
},
"all_routes_note": null
```

| Field | Meaning |
|---|---|
| `count` | how many routes there are from the root (`shortest_route`'s first step; with `--depends-on`, `from`) to the path. glibc in a system has billions |
| `count_capped` | there are at least `count` (2^64-1) routes: more than can be counted |
| `heading`, `via`, `held_heading` | the words nix-trek shows: the heading, what joins the root to `ending`, and the heading of `held_by` |
| `ending` | the end every route shares: from where routes stop differing down to the path. Just the path when they have no step in common |
| `held_by` | the paths that refer to `ending`'s first step on a route, the most routes first: every route comes through one of them, so their `routes` add up to `count` (unless capped). Going further up is `nix-trek why --all` on one's `path` (with `--depends-on`, `nix-trek why <from> --depends-on <its path> --all`). `routes_words`: "3 routes", or "at least …" when capped. Beside another of the same name, `within` names what holds this one (when that tells them apart), else `twin_hash` is the start of its hash. `root`: whose root it is, when a root points at it. `kept_by`: the kinds of root that keep it, as a direct user's (empty when garbage) |

## `nix-trek needs <path|name> --json`, `nix-trek closure <path|name> --json`

What a path needs: its closure size and each direct dependency.

```json
{
  "schema": 1, "nix_trek_version": "0.1.0", "generated_at": 1796899696,
  "path": "/nix/store/7ylb…-nixos-system-…", "name": "nixos-system-…",
  "size_bytes": 16076, "closure_bytes": 1181116006, "closure_paths": 557,
  "dependencies": [
    {"path": "/nix/store/…-etc", "name": "etc", "size_bytes": 60000,
     "closure_bytes": 1180000000, "closure_paths": 540,
     "only_via_bytes": 16986931, "only_via_paths": 30}
  ],
  "commands": [ {"command": "nix-store --query --references /nix/store/7ylb…", "…": "as in impact"} ]
}
```

`only_via_*` is what the app and the text call "adds": what the path
would stop needing without that dependency: the part of its closure reached only through it. It is 0 when
another dependency brings it in too. The answer depends only on the store,
not on GC roots, so both commands work even when roots can't be read.
Then a bare name that several store paths share can't be settled by which
of them is kept, so it may come back `ambiguous` where it otherwise
wouldn't.

`needs` prints the document above. `closure` adds a `closure` list (and
its first command is `nix path-info -r`): the path itself and everything it
needs at any depth, biggest first, each as `{"path", "name",
"size_bytes"}`. Piped as text, `closure` prints `closure`, size and path
lines in place of the `dep` lines.

### With `--build`

What it takes to build the path, rather than run it: the inputs of the
recipe (`.drv`) that makes it, one level (`needs`) or all (`closure`).

```json
{
  "schema": 1, "nix_trek_version": "0.1.0", "generated_at": 1796899696,
  "path": "/nix/store/rc2f…-hello-2.12.2", "name": "hello-2.12.2",
  "recipe": "/nix/store/lagm…-hello-2.12.2.drv", "all": false,
  "inputs": [
    {"kind": "recipe", "path": "/nix/store/…-bash-5.3.drv", "name": "bash-5.3.drv", "on_disk_bytes": 4000000},
    {"kind": "file", "path": "/nix/store/…-fix.patch", "name": "fix.patch", "on_disk_bytes": 912}
  ],
  "takes": {
    "bytes": 1608385008, "here_bytes": 1532867296, "here_paths": 410,
    "fetched_bytes": 75517712, "fetched_paths": 45, "download_bytes": 35361278,
    "built": [], "unreached": [], "caches": ["https://cache.nixos.org"]
  },
  "commands": []
}
```

`on_disk_bytes` is a file's size, or the size of what a recipe made; `null`
when none of that is on this machine. With no recipe here the error is
`no_recipe`.

`takes`, with `needs --build` only, is what building it takes: the outputs
of each input the recipe asks for and its files, with everything those need
to run, each path counted once. It's what Nix gets before it builds, taking
from a binary cache what one has; `closure --build`, all the way down to the
first compiler, has no such total, and no `takes`. `bytes` is all of it:
`here_bytes` (`here_paths`) on this machine already, and `fetched_bytes`
(`fetched_paths`) unpacked from your caches, `download_bytes` packed as
downloaded (`null` when a cache didn't say for one, or nothing is fetched).
`built` names what no cache has, which Nix would build here first, at a
size known only then (not in `bytes`); an input whose path is known only
once it's built (content-addressed) is named by its recipe. `unreached`
names what no cache could be asked about (offline, or a cache that wants a
login Nix doesn't have either): not counted, and not known to be built.
`caches` lists your substituters as Nix's settings give them, options
included, asked only when something isn't here (empty when nothing was
asked). When a recipe the build uses can't be read,
there is no `takes`, and the text says so.

## `nix-trek installed --json`

What is installed, in groups, and who asked for each package. On NixOS it
has Nix evaluate your config (a few seconds, nothing is built);
`--no-config` skips that.

```json
{
  "schema": 1,
  "config": {"read": true, "applied": true},
  "groups": [
    {
      "kind": "config",
      "title": "your system config",
      "packages": [
        {
          "name": "git", "version": "2.51.2",
          "path": "/nix/store/…-git-2.51.2", "bytes": 71768592, "takes_bytes": 96468992,
          "origin": {"kind": "switch", "option": "programs.git.enable", "file": "configuration.nix"},
          "paths": ["/nix/store/…-git-2.51.2", "/nix/store/…-git-2.51.2-doc"]
        }
      ]
    }
  ]
}
```

| Field | Meaning |
|---|---|
| `config.read` | whether the config was read; without it the system is one group |
| `config.applied` | the config gives exactly the packages that are running: the system's, and each user's it lists; absent when not read |
| `config.error` | why it couldn't be read, in Nix's words; on NixOS, also when no config was found (none in /etc/nixos, none named), with how to name one (`--flake`, or the config file). Off NixOS, set only when a flake was named (it can be read on NixOS only). Absent with `--no-config` |
| `config.switches_error` | read, but not which of your settings brought packages: why, in Nix's words. Those packages then count as NixOS's; absent when all is known |
| `groups[].kind` | `not_applied`, `config`, `yours`, `user`, `modules`, `gone`, `nixos`, `system` (who asked isn't known) or `others` |
| `packages[]` | by name, ignoring case (the text lists them biggest first) |
| `packages[].path` | the store path that stands for it; `null` when not installed yet |
| `packages[].version` | its version; several, comma-separated, in Nix's version order, oldest first (`3.9.1, 3.12.8`, as `builtins.compareVersions` sorts them); empty when its name has none |
| `packages[].bytes` | all its own paths, manuals included; not what it needs |
| `packages[].takes_bytes` | with what only it needs: what the system would be rid of without it |
| `packages[].paths` | every store path `bytes` counts: `path` and its manuals, each a path of its own |
| `packages[].wraps` | for a wrapper of yours around a package (`vscodium-libsecret` around `vscodium-1.143`), that package's path: `version` is its version. Absent when it wraps nothing |
| `origin.kind` | `listed` (`file`), `switch` (`option`, `file`: it may have turned on the module by way of another), `profile` (`what`), `module` (`file`) or `nixos` (`module`); absent when not known |
| `config_cost.asks[]` | what your config brings onto the disk, by what asks for it: `file`, `setting` (`null` for what the file lists, else the option that switches packages on), the `packages` and their `bytes` with what only they need (each package's `takes_bytes`, added up). Biggest file first, its list before its settings. Empty when the config wasn't read |
| `config_cost.nixos_bytes`, `nixos_packages` | what NixOS adds by itself, the same way, to measure the rest by |
| `worth_knowing.versions` | packages installed in more than one version, by name |
| `worth_knowing.places` | packages in more than one place of your own (your config, your profiles, a user's packages); what NixOS brings anyway doesn't count |
| `no_profile.points_to` | when `~/.nix-profile` points at a profile that isn't there (nothing installed with `nix profile` yet), where it points, `~` for your home; so your own profile is missing from `groups` for a reason. Absent otherwise |

Use `kind`, not `title`: titles may be reworded.

## `nix-trek find <words> --json`

What matches in the store and in nixpkgs, at most 50 of each.

```json
{
  "schema": 1,
  "query": "pg_isready",
  "store": [], "store_total": 0,
  "list": {"channel": "nixos-25.11", "checked_at": 1796939220, "packages": 132579, "knows_commands": true, "stale": false},
  "packages": [
    {
      "attr": "postgresql", "name": "postgresql", "version": "17.10",
      "description": "Powerful, open source object-relational database system",
      "command": "pg_isready", "commands": ["psql", "pg_dump", "pg_isready"],
      "here": false, "kept_by": [], "unfree": false, "broken": false, "insecure": false, "unsupported": false,
      "install": [
        {"kind": "shell", "how": "try it, without installing", "command": "nix shell 'nixpkgs#postgresql'"}
      ]
    }
  ],
  "packages_total": 7
}
```

| Field | Meaning |
|---|---|
| `list` | the list of nixpkgs that was searched; `null` when there's none (a first `find` gets it; `null` then only as root, or when it couldn't be got) |
| `list.checked_at` | when it was last known to be the latest |
| `list.stale` | that was a week ago or more: `--update` gets a newer one |
| `list.knows_commands` | it says which commands each package gives (from nix-index-database); when `false`, nothing is found by its command (`packages[].command` and `commands` are empty) |
| `store`, `store_total` | at most 50 paths (`{path, name, size_bytes, kept_by}`), and how many match in all; `packages_total` likewise |
| `store[].kept_by` | the kinds of root that keep it, as in `paths`: empty for garbage; `null` when the roots couldn't be read |
| `store` | paths whose name has every word; a pasted store path is that one path, if it's here (else its name is looked for); a word of 7 or more that could be a hash also finds paths whose hash starts with it |
| `query` | `""` for `find --update --json` with nothing to look for: then only `list` is filled, to say which list it got |
| `packages[].command` | the command that matched, if that's why it's here |
| `packages[].here` | this very version is in the store, and kept: the package, not only a part of it such as its manual, libraries or headers (`-man`, `-lib`, `-dev`). By name and version only: another build of them (`curlFull` beside `curl`) can't be told apart. `null` when the roots can't be read |
| `packages[].kept_by` | the kinds of root that keep this version (every build of it together), as `store[].kept_by` names them: two or more is shared, which the text colours "in your store" by. Empty when it isn't here, `null` as `here` is |
| `packages[].unsupported` | made for other kinds of machine |
| `install[].kind` | `run`, `shell`, `profile` or `config` (a NixOS or a Home Manager config: `how` says which) |

## `nix-trek preview --json`

What an update would change, on NixOS. Asks channels.nixos.org what the
latest nixpkgs is and, if there is a newer one, has Nix download it and read
your config against it. `--release` previews the newest NixOS release
instead, and `--unstable` NixOS unstable. `--rebuild` previews a rebuild
with the nixpkgs you have, so what your own edits would change: it compares
with what is running, and downloads only what your edited config needs
that isn't on this machine yet. Unless `--no-cost`, it fills in `cost`: what
it would take.

```json
{
  "schema": 1,
  "have": {"channel": "nixos-25.11", "revision": "b6018f87da91", "date": null, "of_several": [], "channel_guessed": false},
  "latest": true, "ended": true, "unreached": [],
  "targets": [{"name": "nixos-26.11", "revision": "4d32be5ef474bfdd57d7074c70e61e1f029b62af", "kind": "release"}],
  "previewed": "nixos-26.11",
  "preview": {
    "old_version": "25.11.12484.b6018f87da91", "new_version": "26.11.1731.4d32be5ef474",
    "changes": [{"name": "git", "old": "2.51.2", "new": "2.56.1", "yours": true,
                 "origin": {"kind": "switch", "option": "programs.git.enable", "file": "configuration.nix"}}],
    "machine": null,
    "same": 20, "yours_same": 0, "kernel": ["6.18.66", "6.18.67"], "warnings": [], "problems": [], "broken_already": false,
    "rebuild": null
  },
  "outcome": "listed",
  "cost": {"download_bytes": 340483768, "disk_bytes": 1484919930, "after_cleanup_bytes": 546308096, "downloads": 433,
           "sources": [], "compile": [], "written": 186, "free_bytes": 543569944576},
  "cost_error": null
}
```

| Field | Meaning |
|---|---|
| `have.date` | when that commit was made; `null` with channels |
| `have.of_several` | a flake with several nixpkgs, when nothing says which the machine uses (the system running now wasn't made from any of their commits, or it's another machine): every one's input name, the one taken first. Empty when there's no doubt |
| `have.channel_guessed` | channels only: root's channel list couldn't be read (only root can), so `channel` is what NixOS's version says, and a `-small` channel would look the same (`nixos-25.11-small` previewed as `nixos-25.11`). `false` when a channel list said which, and for flakes |
| `ended` | your release gets no more updates: its support ended, about a month after the next release came out |
| `latest` | the one you have is the latest; `null` when there is no telling |
| `targets` | what there is to preview |
| `unreached` | what channels.nixos.org couldn't be asked, in words ("couldn't ask about nixos-unstable: channels.nixos.org answered 503"); what it did answer is offered all the same. Empty when every answer came |
| `targets[].kind` | `flake` (every input of your flake at its newest, as `nix flake update` would; for a flake, in place of `latest`), `latest` (of what you follow), `release` (a newer NixOS), `unstable` or `rebuild` |
| `previewed`, `preview` | `null` when there was nothing to preview |
| `outcome` | what the preview comes to: `would_not_build` (`problems` says why), `nothing` (a rebuild gives what is running, or an update the same packages), `listed` (what would change is listed) or `unnamed` (the system would change, but in nothing nix-trek can name: a user, a group or a startup script, say); `null` with no preview |
| `changes[].old`, `.new` | its versions; several, comma-separated, oldest first in Nix's version order (`3.9.1, 3.12.8`). `null`: not there before, or gone after. Both `""`: it has no version, but what it's made of changes (a wrapper or a script your config lists) |
| `preview.old_version`, `.new_version` | NixOS's version before and after, as `nixos-version` prints it: with `--rebuild` that's the system's label, which starts with any `system.nixos.tags` (`lxc-25.11…`) |
| `preview.machine` | which of a flake's machines it is about; `null` with channels |
| `changes[].origin` | what asks for it, as in `installed`; `null` when that isn't known |
| `changes[].yours` | your config asks for it, or, for a dependency, only a package of yours needs it (it's `inside` one, or one wraps it: `chromium` in `chromium-libsecret`); what Installed last read of your config counts, not your profiles. `null` when that isn't known |
| `same`, `yours_same` | packages that stay as they are |
| `cost` | unless `--no-cost`; then `null` |
| `cost_error` | why `cost` is `null` although it was asked for: it couldn't be worked out, or there is nothing to work out (your config wouldn't build, or gives what is running). The preview is still there. Otherwise `null` |
| `cost.disk_bytes` | the download, unpacked |
| `cost.downloads` | how many paths would be downloaded |
| `cost.free_bytes` | room left where the store is; `null` when that can't be read |
| `cost.after_cleanup_bytes` | about how much more the store takes once old generations are deleted and cleaned up: what arrives, less the old versions only system generations kept. Worked out path by path from the new system when its preview is whole; else guessed from package names. What is built here counts as big as the same thing in the running system. `null` for `--rebuild` |
| `cost.old_kept_bytes` | of the old versions it replaces, what other roots keep too, so they stay after a cleanup: why `after_cleanup_bytes` can be far more than the system grows. 0 for `--rebuild` |
| `cost.old_kept_by` | which kinds of root those are, as `kept_by` names them |
| `cost.sources` | what Nix would get from elsewhere than a cache, by name (a program's own download, source code to compile); its size isn't known until it's fetched, so `download_bytes` and `disk_bytes` leave it out |
| `cost.compile` | what this machine would have to compile, since no cache has it ready-made |
| `cost.written` | small files NixOS makes for this machine alone |
| `cost.dependencies` | everything else that would change, at any depth, of what would arrive: as `changes`, with `dependency: true`; `old` is `null` for what's new, `path` the path that would be downloaded. What would go isn't known before it's built |
| `cost.rebuilt` | how many would arrive at the version running, rebuilt |
| `preview.rebuild` | with `--rebuild`, the rest of what would change; otherwise `null` |
| `rebuild.applied` | your config gives exactly what is running; `null` when there is no telling |
| `rebuild.pieces[]` | services and files in /etc: `kind` (`service`, `file`), `name`, `what` (`added`, `removed`, `changed`), and for a service of your config (`systemd.services`) that changes `on_change`: what a rebuild does to it if it's running, as your config says (`restart`, `reload` or `nothing`); `null` for anything else (a target, a timer, a unit only systemd or a package has) or when two built systems are compared |
| `rebuild.unknown_to_git` | files of your flake that Nix leaves out, because Git doesn't know them: the first 20 |
| `rebuild.unknown_to_git_total` | how many there are in all, listed or not |
| `warnings` | what NixOS would warn about, that it doesn't already |
| `problems` | why your config wouldn't build with it; empty when nothing says it wouldn't. An update lists them all, including those there before it; needing `--impure` only when the update brings that |
| `broken_already` | your config wouldn't build as it is now either, so the problems aren't the update's |
| `kernel` | from and to, when it changes: that takes a restart |
| `inputs` | a flake updated (`flake`): the inputs it would move, each `{name, from, to}`, when the commit it's at and the one it would be at were made (seconds since 1970, `null` if its lock doesn't say); left out when none |

Only packages you can use directly are compared, not what they need in turn.

## `nix-trek compare [<profile>] <a> [<b>] --json`

What differs between two generations: of the system, or of the profile named
(`system`, `profile` for your own, or its path). Without `<b>`, the one in
use.

```json
{
  "schema": 1,
  "profile": "system",
  "old": {"generation": 4, "path": "/nix/store/a15y…", "created": 1796864341, "current": false},
  "new": {"generation": 6, "path": "/nix/store/7ylb…", "created": 1796889862, "current": true},
  "identical": false,
  "changes": [{"name": "ghostty", "old": null, "new": "1.3.1", "yours": null, "origin": null}],
  "same": 64,
  "pieces": [{"kind": "service", "name": "dbus.service", "what": "changed"}],
  "kernel": null
}
```

`old` is always the lower number. `changes` and `pieces` are as in `preview`.
`changes[].dependency` is there, `true`, for what isn't one of the system's
packages but something they need, at any depth, as `nix store diff-closures`
sees it. `inside` names the one package that alone needs it (`chromium` is
inside a config's own `chromium-libsecret`); `path` is its store path, the
new one, or the old when it went. Piped as text its kind is `dependency`.
`via`, when there, says a package's own version stayed, and `old` and `new`
are those of what changed inside it alone (`man-db` via `groff`, 1.23.0 →
1.24.2).
`brought`, when there, lists what came or went with a package and only it
needs (git brings gettext), biggest first, each a change like this one with
`bytes`, what its paths that came or went take; `was_there` is `true` for one new as yours that
was on disk already, there for something else. `rebuilt_names` lists the packages
`rebuilt` counts, and `rebuilt_bytes` is what their new copies take (in
`preview`, `rebuilt` is left out when it is 0; in `compare` it is always
there). `more`, between generations (and in an update's preview, unless `--no-cost`), lists everything else
`nix store diff-closures` does, as changes: what has no version (unit
files, wrappers, scripts) and the systems themselves.

Sizes, as `nix store diff-closures` gives them: every change (in
`changes`, their `brought` and `more`) has `bytes_before` and
`bytes_after`, what all the paths of its name take in the old closure and
the new; `rebuilt_sizes` gives the same for each of `rebuilt_names`
(`name`, `bytes_before`, `bytes_after`), and `closure_bytes_before`,
`closure_bytes_after` and `closure_delta_bytes` (signed) what the
closures take in all. Names are as nix-trek splits them, which now and
then groups a path otherwise than diff-closures (`cowsay-quiet` is a
name of its own here). In an update's preview they're there unless
`--no-cost`; what would be built here counts as big as the same thing in
the running system (its initrd, its kernel modules), or 0 when it has
none, until it is built. Those it has none for are `unsized_built`, by
name (an update from a channel builds nixpkgs' own source, 200 MiB and
more); piped, a line of kind `unsized_built` each. The text says
"size with all it needs: …, not counting some of what's built here".
What would be downloaded that none of the caches gave a size for counts
0, and nothing it needs is counted: those are `unsized_fetched`, by name;
piped, a line of kind `unsized_fetched` each; the text says how many
("not counting 2 downloads no cache gave a size for"), and
`cost.after_cleanup_bytes` is then Nix's own total, less what goes. The
new system is compared with the whole one running: booted into a
specialisation, with the system it is part of, all its specialisations
in it, as the new one has them.
Piped, every change line ends with the two sizes, and a last line of kind
`closure_bytes` has the totals before and after in the second and third
columns.

## `nix-trek compare <path|name> <path|name> --json`

What differs between any two store paths, given as paths or names (as
for `why`). The same document as for two generations, with `old` and
`new` as paths, the one that came into the store first as `old`, and no
`profile`. The two paths' own change is in `more` (piped, kind `store`);
`changes` holds what they need:

```json
{
  "schema": 1,
  "old": {"path": "/nix/store/…-firefox-145.0", "name": "firefox-145.0",
          "added": 1796864341, "size_bytes": 260046848},
  "new": {"path": "/nix/store/…-firefox-146.0", "name": "firefox-146.0",
          "added": 1796889862, "size_bytes": 260046848},
  "identical": false,
  "changes": [{"name": "nss", "old": "3.117", "new": "3.118", "dependency": true}],
  "closure_bytes_before": 801112064, "closure_bytes_after": 802160640,
  "closure_delta_bytes": 1048576
}
```

`added` is when it came into the store (Unix seconds), `null` when
unknown; `size_bytes` is the path alone. Everything else is as for two
generations. Two paths that need the same things have no `changes`:
only their own files differ, and the closure sizes say by how much.

## `nix-trek config --json`

What each file of your NixOS config sets.

```json
{
  "schema": 1,
  "machine": "pc",
  "files": [
    {"name": "configuration.nix", "path": "/etc/nixos/configuration.nix",
     "settings": [
       {"name": "networking.useDHCP", "option": "networking.useDHCP",
        "described_by": "networking.useDHCP", "line": 40,
        "value": {"kind": "bool", "text": "false", "items": []}, "on": true, "force": null}
     ]}
  ],
  "flake": {
    "dir": "/home/me/config", "problem": null,
    "inputs": [
      {"name": "nixpkgs", "from": "github:NixOS/nixpkgs", "branch": "nixos-25.11",
       "revision": "b6018f87da91…", "date": 1782847189, "pinned": false, "needs": [],
       "line": 5, "worry": "ended"}
    ],
    "copies": [
      {"what": "nixpkgs", "all": [
        {"path": ["nixpkgs"], "revision": "b6018f87da91…", "date": 1782847189, "instead": null},
        {"path": ["home-manager", "nixpkgs"], "revision": "687f05a9184c…", "date": 1780000000,
         "instead": "inputs.home-manager.inputs.nixpkgs.follows = \"nixpkgs\";"}
      ]}
    ]
  },
  "options": {
    "networking.useDHCP": {
      "description": "Whether to use DHCP…", "type": "boolean",
      "default": {"kind": "bool", "text": "true", "items": []},
      "value": {"kind": "bool", "text": "false", "items": []},
      "set_by": ["configuration.nix"], "declared": ["NixOS (tasks/network-interfaces)"]
    }
  }
}
```

| Field | Meaning |
|---|---|
| `settings[].option` | the option it belongs to: `users.users` for `users.users.me.uid` |
| `settings[].described_by` | the option in `options` whose description is about it: its option, or one of that option's own (`users.users.<name>.extraGroups`, with only a description, type and where it's declared); `null` when only the option it's part of is known |
| `settings[].item_lines` | a list written out in its file: the line of each thing in it, as far as `value.items` goes; left out when the list is built otherwise (`++`, a function) |
| `settings[].on` | false inside an `if` that doesn't hold |
| `settings[].force` | how hard it insists: 50 for `mkForce`, 1000 for `mkDefault`; otherwise `null` |
| `settings[].idle` | why it seems to do nothing: `"not_now"`, `{"overruled": [files]}` or `{"off": "services.nginx.enable"}`; otherwise `null` |
| `settings[].as_normal` | it's set to the option's default, and nothing of yours says it beats another (`mkForce`, or another line of yours) |
| `value.kind` | `bool`, `int`, `string`, `list`, `package`, `null`…; `unknown` when it can't be looked at |
| `value.text` | at most its first 300 characters; `value.lines` is then how many lines it has in all. A list's `text` is how many items it has (`"2"`) |
| `value.items` | a list's, or its first 60 |
| `missing` | what isn't read: `flake_nix` (modules written straight into flake.nix, when they can't be), `home_manager` (when it isn't part of this config, or its part can't be read), `values` (what settings come to, and an option's default unless NixOS's `defaultText` gives it, when only what's written can be read) |
| `problem` | why part of it can't be read, when the rest could; `missing` says which part |
| `machine` | which of a flake's `nixosConfigurations` was read: the one named, the host's, or the flake's only one when none was named; `null` without a flake |
| `settings[].home` | whose Home Manager sets it; `null` for NixOS. Its options are under `home-manager.users.<name>.` in `options` |
| `flake` | `null` without one; `problem` says why there are no inputs. It comes from flake.lock alone, so when the config can't be read, the `config` error has it too (`error.flake`) |
| `options.*.off` | the switch above it that is off (`services.nginx.enable` for `services.nginx.virtualHosts`), so what it sets does nothing; otherwise `null` |
| `inputs[].needs` | the inputs it needs itself, each `{name, follows}`: `follows` is the input of yours it makes do with, as flake.nix writes it (`home-manager/nixpkgs`), or `null` when it has its own |
| `inputs[].worry` | `ended` (a NixOS release that gets no more updates), `old` (a nixpkgs from over 60 days ago) or `null` |
| `copies` | what there are several versions of, when an input brought one in (several of your own alone aren't listed); `instead` is the line for flake.nix that makes do with yours |
| `options.*.value` | what it comes to once every file has had its say; `null` unless it's simple |

## `nix-trek cleanup --json`

What a cleanup would do. It never does it: with `--json` nothing is deleted.
`--older-than 30d` also selects the older generations made at least that
many days ago, but for the newest of those in each profile: it was the one
in use then, so it stays to go back to. `--older-than 0d` selects every
older generation.

```json
{
  "schema": 1,
  "frees_bytes": 3402708664, "frees_paths": 775,
  "boot_menu_behind": false, "finishes_stopped": false, "system_runs_from": null,
  "open_shells_kept": true,
  "steps": [
    {"kind": "delete_generations", "what": "delete generations 3, 4 of the system",
     "command": "sudo nix-env -p /nix/var/nix/profiles/system --delete-generations 3 4",
     "needs_sudo": true}
  ],
  "generations": [
    {"profile": "system", "generation": 4, "created": 1796864341,
     "frees_alone_bytes": 204184, "needs_sudo": true, "older": true, "selected": true,
     "kept": null}
  ],
  "profiles": [
    {"profile": "system", "deleted": [{"from": 1, "to": 2}]}
  ],
  "projects": [
    {"folder": "/home/me/src/webapp", "links": ["/home/me/src/webapp/.direnv/flake-profile-a5d5b61a"],
     "made": 1796861797, "frees_alone_bytes": 47372728, "selected": false}
  ]
}
```

| Field | Meaning |
|---|---|
| `frees_bytes` | what would leave the store: everything garbage, and what only the selected generations and projects keep |
| `boot_menu_behind` | an earlier cleanup deleted generations of the system but couldn't take them out of the boot menu; this one brings it up to date first, even with nothing to delete |
| `system_runs_from` | the name of the profile of its own (`nixos-rebuild -p`) the running system is from, or `null`; then the system's generations aren't listed and the boot menu isn't written, which would choose what starts |
| `open_shells_kept` | what an open `nix shell` or `nix develop` only has on its PATH counts as in use; `false` on macOS, where Nix sees only the programs running, so a cleanup can delete it |
| `finishes_stopped` | the last cleanup was stopped while Nix was deleting from the store, so part of what it started on may still be on disk; this one deletes it too, which `frees_bytes` can't count |
| `steps[].kind` | `remove_links`, `delete_generations`, `boot_menu` or `collect`, in the order they would run; use it rather than `what` |
| `generations[].kept` | why it is never deleted: `in_use` (its profile points to it and, for the system, it runs), `starts_next` (the system profile points to it while another runs, so NixOS starts it at the next restart), `running` or `booted`; `null` when it may be |
| `generations[].older` | older than the generation in use; a newer one is there because you went back, and `--older-than` never selects it |
| `generations[].selected` | whether this cleanup would delete it |
| `generations[].loses` | what deleting it loses, that no generation left has (those this cleanup deletes count as gone): `packages[]` (`name`, `versions` only it has, `kept`: the versions left, empty when none) and `settings[]` (services and /etc files, as `sshd.service`, `/etc/hostname`, it alone has as they are), and `settings_compared`: whether there were settings to compare (a system's; false for a user profile, whose `settings` is then always empty); `null` when it's kept. Piped as text, a `loses` line each |
| `profiles[]` | the profiles `generations` lists, in its order: `profile` (its name there) and `deleted`, the numbers missing from its run from 1 to the newest, so generations deleted before (Nix never reuses a number): a `{"from", "to"}` range each, oldest first, `from` = `to` for one; empty when none is. `remove_by_hand`, only for a profile of yours that isn't your default one, Home Manager's, channels or the system: how to remove the whole profile yourself, as a command (`command`, `what`, `parts`, `changes`), since a cleanup never deletes the generation in use. It deletes the older generations with `nix profile wipe-history`, then `rm`s the profile's link and its current generation's, each named. With it, `also`: the other roots at its generation in use (`category`, `description`, as a root's `also`), which keep what it keeps after it goes; omitted when none |
| `projects[]` | the links your builds and dev shells left, by the folder they are in (`folder`, `links`); `selected` with `--links` (with `--older-than`, those at least that old). A cleanup removes only the `links`, never the folder |

Other people's profiles, and any whose generation in use isn't known, are
left out.

## `nix-trek paths [--garbage] [--top <n>] --json`

Every store path, biggest first: what it is and what keeps it. With
`--garbage`, only what nothing keeps, which is what `nix-store --gc
--print-dead` lists (but for stray files gc also deletes that were never
registered, like a `.lock` left behind). With `--top`, the n biggest.

```json
{
  "schema": 1,
  "garbage_only": true,
  "top": 2,
  "total_paths": 4936,
  "total_bytes": 3610843168,
  "paths": [
    {"path": "/nix/store/…-rustc-1.99.1", "name": "rustc-1.99.1",
     "size_bytes": 1117749240, "garbage": true, "kept_by": [], "added": 1797195465}
  ]
}
```

| Field | Meaning |
|---|---|
| `garbage_only`, `top` | what was asked for; `top` is `null` without `--top` |
| `total_paths`, `total_bytes` | all there are of what was asked for, before `--top` cuts the list |
| `paths[].kept_by` | the kinds of root that keep it (as `category` in `roots`); empty for garbage |
| `paths[].added` | when it came into the store (Unix seconds); `null` when unknown |

## `nix-trek together --json`

The sharing map: space several roots keep together, grouped by exactly which roots.

```json
{
  "schema": 1, "nix_trek_version": "0.1.0", "generated_at": 1796899696,
  "provenance": {"…": "as in status"},
  "kept_together_bytes": 1610612736, "kept_together_paths": 2417,
  "groups": [
    {"biggest": {"path": "/nix/store/…-systemd-258.7", "name": "systemd-258.7", "size_bytes": 60000000},
     "bytes": 368050176, "paths": 134,
     "kept_by_summary": "system 1–4, 6 + running programs (80 paths)",
     "kept_by": [{"target": "/nix/store/…-nixos-system-…", "category": "system_generations",
                  "description": "system, generation 6 (current system)"}],
     "running_programs": [{"target": "/nix/store/…-systemd-258.7", "category": "running_programs",
                           "description": "systemd-258.7 (in use)"}],
     "shared_by_kinds": true}
  ],
  "limits": [],
  "commands": [ {"command": null, "note": "no Nix command answers this; nix-trek works it out from the reference graph", "…": "as in impact"} ]
}
```

Groups come biggest first. Every path in a group is reached by exactly the
roots in `kept_by` (running programs aside), so removing all of them, and
nothing else, lets gc delete it. Running programs count as one root:
`running_programs` lists those that use any of it, and when it is not empty
every path in the group is used by at least one of them. Paths kept by one
root are not listed: they are that root's `frees_alone` in `roots`. Nor
are paths only running programs keep: when two or more programs share
them, they are in no program's `frees_alone` either, and are freed only
once all of those programs have stopped.

`kept_together_bytes` is what two or more *roots* keep. `status`'s
`shared_bytes` is what two or more *kinds* of root keep, so it's less:
four system generations are one kind. `shared_by_kinds` says which a group
is: `true` when its roots are of two or more kinds (it's in status's
shared bucket), `false` when one kind keeps it all. Piped as text, the
last column says the same: `shared` or `kept`.

## `nix-trek settings --json`

nix-trek's own settings, and where each came from.

```json
{
  "schema": 1, "nix_trek_version": "0.1.0", "generated_at": 1796899696,
  "file": "/home/me/.config/nix-trek/config.toml",
  "settings": [
    {"key": "color", "env": "NIX_TREK_COLOR", "value": "never", "origin": "config file"},
    {"key": "flake", "env": "NIX_TREK_FLAKE", "value": "", "origin": "default"}
  ]
}
```

| Field | Meaning |
|---|---|
| `file` | the config file in use; `null` when there is none |
| `settings[].key` | its name in the config file; the flag is `--<key>` |
| `settings[].env` | the environment variable that sets it |
| `settings[].origin` | where `value` came from: `flag`, `environment`, `config file` or `default` |

## Plain text (piped)

`--color always` gives the text people read, even when piped. Neither
`--json` nor piped output is ever paged: only text on a terminal is.

Without `--json`, output piped to another program is plain: tab-separated,
raw bytes, one record per line, with the JSON's names and in its order. A
command that lists one kind of thing (roots, together, paths, installed,
find, config, compare, preview) prints a line per thing. The others print a line
per field: its JSON name (dotted when nested: `store.bytes`), then its
value; a list gives a line per entry, named after the list, with that
entry's fields in order. `null` is an empty column; `true` and `false` are
words.

```
$ nix-trek roots | sort -n | tail -3
137363456	1181116006	system_generations	/nix/store/w27g…	system, generation 3 (current system)
```

Fields: frees-alone bytes, closure bytes, category, target, description,
what other roots keep too of its closure (bytes, "with others"), and of
what it frees alone, its recipes (`recipes_bytes`, then how many:
`recipes_paths`), and `frees_nothing` (empty when it frees something).

`nix-trek installed` piped: group kind, then the package's fields in the
JSON's order: name, version, path, bytes (its own paths), takes_bytes
(with what only it needs: what the app and the text show under "takes
up"), where it comes from, its `paths` (comma-separated) and what it
`wraps` (empty when nothing). Then a `config_cost` line for each of
`config_cost.asks` (file, setting or empty, bytes, packages by comma), a
`nixos_cost` line (bytes and package count in the fourth and fifth
columns), a `several_versions` or `several_places` line for each name
in `worth_knowing`, and a `no_profile` line with where `~/.nix-profile`
points when that's nowhere.

`nix-trek find` piped: `store`, name, path, `size_bytes`, the kinds of root
that keep it (comma-separated, as `kept_by`; empty for garbage, or when the
roots couldn't be read); or `nixpkgs`, name to install
it by, version, the command that matched, description. Each list stops at
50; when one was cut, stderr says how many of how many it lists (`the first
50 of 1,535 matches in your store are listed`), so count the matches with
`--json`'s `store_total` and `packages_total`, not `wc -l`.

`nix-trek preview` piped: first, always, a line of kind `outcome`, with
the JSON's `outcome` in the first column (`listed`, `nothing`,
`would_not_build`, `unnamed`), empty when nothing was previewed (stderr
says why: you have the latest, there is no newer release). Then a line
each: package, version now, version after, `yours`,
`nixos` or `dependency` (empty when that isn't known), followed by `via
<package>` when its versions are what changed inside it; a package without a
version says `added` or `removed` instead. What working out the cost
found would change beyond the preview (when it couldn't make it whole)
comes as `dependency` lines after them (`yours` for what only a package
of yours needs), leaving out names already said,
as the screen does. As `compare` has them, then:
`brought by <package>`, `rebuilt` and `store` lines, so that (with the cost
worked out, as it is unless `--no-cost`) every line `nix store
diff-closures` would print for the update is a line here. Then services and files as `compare` has
them, `kernel` (before, after), for a flake updated each input it would
move (name, when its commit was made before and after, kind `input`),
what NixOS would newly warn about
(`warning`) and why it wouldn't build (`problem`), each with its text
first, a line of kind `other` when something would change that nix-trek
can't name, and (unless `--no-cost`) the lines of kind `cost` (`download_bytes`,
`disk_bytes`, `after_cleanup_bytes` when known, and `old_kept_bytes` with
`old_kept_by` in the second column, comma-separated, when other roots keep
old versions; the number in the third column) and the packages it
would `compile` and the `source` it would fetch, by name. Last, when the
channel is only what NixOS's version says (`have.channel_guessed`), a line
of kind `channel_guessed` with that channel first, previewed or not. stderr
says what it comes to (nothing would change, it wouldn't build, or
something it can't name), names the files Git doesn't know and, as the
screen does, says whether your release gets no more updates, which newer
one is out, and what it assumed.

`nix-trek config` piped: file, line, setting, its value, and why it seems
to do nothing (empty when it doesn't). A list's value is its things
joined by ", ", and nothing else: of a long list Nix sends only the
first so many, and stderr says, for each list cut short, how many of how
many are listed (the text says "40 items: a, b …" there). When the
list isn't the whole config, stderr says so too, as the text does below
the settings: why part of it can't be read (the JSON's `problem`) and a
`not shown:` line for each part left out (`missing`).

`nix-trek compare` piped (two generations, or two paths): name, before, after, then its kind: `package`,
`package via <package>` (the versions are of what changed inside it),
`dependency`, `brought by <package>` (needed by that package alone, came
or went with it), `rebuilt` (same version, a new copy; no versions),
`store` (what has no version: unit files, wrappers, the systems),
`service`, `file` or `kernel`, and last a `closure_bytes` line (before
and after). Something added or removed without a version says `added` or
`removed` in its column. With these, every line
`nix store diff-closures` prints is a line here.

`nix-trek status` piped: `store.paths` … `store.shared_bytes`, a
`breakdown` line per bucket (bucket, category, bytes, paths, roots,
label, freed_by), `system_generation.*` on NixOS, `roots.total`, `roots.hidden`,
`roots.unresolved`, and a `warnings` and `limits` line each (its kind,
then its fields). It ends with what the JSON's `system` and
`provenance` say, a line per field (`system.os`, `system.nix_version`,
`provenance.store_source`, …); `system.boot` is an empty column when
there's no boot partition of its own, else a line per field of it
(`system.boot.free_bytes`), and a list such as `system.notes` a line per
entry. Without the roots, only `store.paths` and `store.bytes`, then
those lines, and stderr says why (with `--watch` too, with each such
reading).

`why`, `impact`, `needs` and `closure` piped, after `path` and `name`:
`resolved_from` and an `alternatives` line each (path, name, size_bytes).

`nix-trek why` piped: `path`, `name`, `size_bytes`, `garbage`, then
`kept_by`, `held_directly_by` and `route_from` lines (a root: target,
category, description, frees_alone_bytes, recipes_bytes, closure_bytes,
recipes_paths, frees_nothing), after each `kept_by` its `kept_by_also`
lines (target, category, description: the other roots at its target),
`shortest_route` lines (path, name, size_bytes), `direct_users` lines
(path, name, size_bytes, kept_by: the kinds, comma-separated), and
`garbage_direct_users`; with `--all`, an `all_routes_note` line when
there is one, an `all_routes.count` line, an `all_routes.count_capped`
line, an `all_routes.ending` line each (path, name, size_bytes), and an
`all_routes.held_by` line each (path, name, size_bytes, routes, within,
root, kept_by: the kinds, comma-separated); a `who_asked` line when it's
known (says, then the origin's kind and fields); last, the layout the
text has: `itself_heading` and `no_other_root` when there are, an
`others` line (the indexes, comma-separated) when not empty, and
`others_heading` and `running_heading` when there are; then a `nixpkgs`
line (text, channel, match, version, attr) when there is one; then, with
`--depends-on`, a `from` line (path, name, size_bytes, resolved_from,
called), a `from.alternatives` line each (path, name, size_bytes) and a
`through` line. With `--depends-on` the text shows the route alone, but
the piped lines are still all of the document's, the layout ones
included.

`nix-trek impact` piped: `path`, `name`, `size_bytes`,
`closure_bytes`, `closure_paths`, `came_from` (kind, cache) when it isn't
a recipe, `nix_name`, `what_it_is`, `added`, `biggest_inside` lines (name,
bytes), `garbage`, `held_by` and `direct_users` lines as `why` has them,
`garbage_direct_users`, `frees_if_holders_removed_bytes`,
`frees_if_holders_removed_paths` and `running_system`; then a `nixpkgs`
line (text, channel, match, version, attr) when there is one.

`nix-trek needs` piped: `path`, `name`, `size_bytes`, `closure_bytes`,
`closure_paths`, then a `dependencies` line each (path, name, size_bytes,
closure_bytes, closure_paths, only_via_bytes, only_via_paths); `closure`
adds a `closure` line for each path of it (path, name, size_bytes). With
`--build`: `path`, `name`, `recipe`, `all`, then an `inputs` line each
(`recipe` or `file`, path, name, bytes on disk, empty when none); `needs
--build` then adds a `takes` line (bytes, here_bytes, here_paths,
fetched_bytes, download_bytes, fetched_paths), a `built` line for each name in `built`
and an `unreached` line for each in `unreached`.

`nix-trek settings` piped: `file` (empty when there is none), then a
`settings` line each: key, environment variable, value, where it came from.

`nix-trek cleanup` piped: `frees_bytes`, `frees_paths`, a `steps` line
each (kind, what, command, needs_sudo), `boot_menu_behind`,
`system_runs_from`, `finishes_stopped`, `open_shells_kept`, a
`generations` line each (profile, generation, created, frees_alone_bytes,
needs_sudo, older, selected, kept), each followed by its
`generations.loses` lines (profile, generation, `packages` or `settings`,
name, and for a package the versions that go and those kept), a
`profiles.deleted` line per range of deleted generations (profile, from,
to) and a `profiles.remove_by_hand` line (profile, command) for a profile
that has one, with a `profiles.also` line (profile, root) for each other
root at its generation in use, then a `projects` line each (folder, links, made, frees_alone_bytes,
selected).

`nix-trek paths` piped: a path each, biggest first: path, name,
size_bytes, garbage, kept_by (comma-separated), added.

`nix-trek together` piped: group bytes, path count, biggest path, kept-by
summary, and `shared` (kept by two or more kinds of root) or `kept` (one
kind).
