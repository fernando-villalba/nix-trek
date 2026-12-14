# nix-trek

See what is on your Nix system, why it is there, and what removing it would
free.

![nix-trek's home page: a map of the Nix store, the generations, and its status](docs/home.png)

Nix knows everything shown here, but spreads it across a dozen commands
with different vocabularies. nix-trek puts it in one place:

- **Sizes that add up.** Every path in the store is in exactly one row:
  kept by one kind of root, shared, or garbage. The rows sum to the store.
- **What a root frees alone.** Removing system generation 2 frees 2 MiB,
  not the 998 MiB its closure weighs, because generation 3 shares the rest.
- **What you asked for.** Which packages your config lists, which a setting
  like `programs.git.enable` brought, and which came with NixOS; and what
  you changed in your config but haven't applied yet.
- **Why something is kept.** Select any path to see the roots holding it
  and what uses it directly, one level at a time.
- **See an update before you make it.** On NixOS, Generations has one more
  at the top, "next": which packages an update would change, or a newer
  release. Nothing is built or installed to find out.
- **Search everything.** `s` looks in your store and in all of nixpkgs: by
  name, by command (`pg_isready` is in `postgresql`) or by purpose. Then
  it gives you the command to try it, install it or add it to your config.
- **The Nix command behind every view**, one key away (`c`). Where Nix has no command for it, nix-trek says so.

- **Safe cleanup.** Tick the old generations you can do without and see
  exactly what would go, and how much space that frees, before anything is
  deleted. The system you are running, and the one you booted, can't be
  ticked. On NixOS it also refreshes the boot menu, so it never offers a
  system that is gone.

Apart from a cleanup, nix-trek only reads. A cleanup runs Nix's own
commands, which it shows you first; nix-trek never writes to the store or
its database itself.

## Use it

```sh
nix run github:fernando-villalba/nix-trek            # the full-screen app
nix run github:fernando-villalba/nix-trek -- status  # one screen of text
```

| Command | Answers |
|---|---|
| `nix-trek` | the full-screen app |
| `nix-trek status` | how big is the store, what is garbage, is a reboot pending |
| `nix-trek installed` | what is installed, and who asked for it: you, or NixOS by itself |
| `nix-trek find <words>` | which package is it, and how do I get it? (`--update` gets the latest list of nixpkgs) |
| `nix-trek compare 3 5` | what differs between two generations (`compare profile 3 5`: your own profile's) |
| `nix-trek preview` | what an update would change, without making it (`--release`: the newest NixOS; `--unstable`: unstable; `--rebuild`: just your own edits; `--no-cost`: skip what to download and compile, quicker) |
| `nix-trek cleanup` | what a cleanup would delete; it asks before doing it (`--projects`: also what your projects built; `--older-than 30d`: old generations too) |
| `nix-trek roots` | every GC root and what it frees alone |
| `nix-trek shared` | space several roots keep together, grouped by exactly which roots |
| `nix-trek paths` | every store path, biggest first, and what keeps it (`--garbage`: only what gc would delete; `--top 20`: the 20 biggest) |
| `nix-trek why <path or name>` | why it's here: every root that keeps it, the shortest route from one, what uses it |
| `nix-trek needs <path or name>` | what it needs directly, and what only each dependency brings in |
| `nix-trek closure <path or name>` | everything it needs, at every level |
| `nix-trek needs --build <path or name>` | what it takes to *build* it, rather than run it (also `closure --build`) |
| `nix-trek impact <path or name>` | what keeps this alive, and what would removing that free |
| `nix-trek config` | what each file of your NixOS config sets |
| `nix-trek settings` | nix-trek's own settings and where each came from |

Every command but `--help` and `--version` takes `--json` (a stable,
versioned format; see [docs/json.md](docs/json.md)). `status --json
--watch` prints a new line whenever the store changes, for desktop
widgets. Piped output is plain tab-separated text.

In the app: Enter shows what the selection needs (keep going down), `w`
asks why it's here, `x` cleans up, `f` lists what removing a root would free, `/` filters the list on screen, `o` sorts it, `s` searches your store and nixpkgs, and `c`
lists the Nix commands for what you're looking at, each explained, ready to copy.
Space leads to every root, and to the sharing map: space several roots keep
together, grouped by exactly which roots. `?` explains the page you are on, and Nix
itself, using your own system's numbers. The key bar shows only the keys that work on the
selected row.

Nix hides from normal users which running program holds a path. Pass
`--sudo` (or "name hidden programs" in the app's list of roots) to name them: only `nix-store --gc
--print-roots` runs elevated, never nix-trek itself. On Linux only: on macOS
Nix doesn't name them even to root.

Searching nixpkgs takes a list of what is in it, which nix-trek downloads
(12 MB, with `curl`) from channels.nixos.org when you ask it to, and offers
again after a week. With it comes, from github.com (nix-community's
nix-index-database), which commands each package gives you.
Opening "next" asks channels.nixos.org what the latest nixpkgs is, and a
preview has Nix download it, then asks its binary cache (cache.nixos.org,
usually) what is ready-made there and what each of those refers to
(`--no-cost` skips that). Reading your config
lets Nix download what it needs that isn't on this machine yet, as a
rebuild would. Nothing else goes over the network.

### Settings

| Setting | Flag | Variable | Values |
|---|---|---|---|
| colour | `--color` | `NIX_TREK_COLOR` | `auto`, `always`, `never` |
| store source | `--source` | `NIX_TREK_SOURCE` | `auto`, `database`, `nix` |
| database | `--db` | `NIX_TREK_DB` | a path |
| your NixOS flake | `--flake` | `NIX_TREK_FLAKE` | `folder` or `folder#name`; empty: /etc/nixos |

Precedence: flag, then variable, then `$XDG_CONFIG_HOME/nix-trek/config.toml`
(`key = value` lines, optional), then default. `NO_COLOR` is respected.

## How it works

- **The store graph** comes from Nix's own SQLite database, opened
  read-only: the whole store in milliseconds. If the database is missing,
  unreadable or has an unknown schema, nix-trek falls back to `nix
  path-info --all --json` and says it is in slow mode.
- **GC roots** come from `nix-store --gc --print-roots`, exactly the set
  gc uses.
- **Liveness follows gc's rules**, including `keep-derivations` and
  `keep-outputs`. A test checks that nix-trek's garbage set matches `nix-store
  --gc --print-dead` exactly.
- **"Frees alone"** is a dominator tree: a path is freed by removing a
  root exactly when every route to it passes through that root.

Measured on a synthetic 100,000-path store: database read 87 ms, analysis
68 ms, 37 MiB peak memory. Listing GC roots is Nix's part and takes
40–300 ms depending on the platform; the app draws before it finishes.

## Develop

```sh
nix develop                 # Rust toolchain
cargo run                   # the app
cargo run -- status         # the CLI
scripts/check.sh            # format, lints, all tests, on the Mac and the dev VM
```

| Path | What |
|---|---|
| `crates/trek-core` | the query engine: store snapshot, roots, analysis, JSON documents |
| `crates/nix-trek` | the binary: CLI text output, settings, the TUI |
| `crates/trek-core/tests/live_store.rs` | checks against the real store: nix-trek must agree with Nix |
| `crates/trek-core/examples/bench.rs` | `cargo run --release -p trek-core --example bench -- 100000` |
| `scripts/vm.sh` | run a command in the dev VM |
| `scripts/seed.sh` | give a fresh dev VM some history: generations, results, garbage paths |
| `DESIGN.md` | the product design |

`NIX_TREK_SNAPSHOT=120x40 NIX_TREK_KEYS="enter,down,print" nix-trek`
renders the app as text without a terminal, for reviews and tests.
`NIX_TREK_TIMINGS=1` prints how long each phase took.

## License

[MIT](LICENSE)
