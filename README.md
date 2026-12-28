# nix-trek

Your Nix system is a store, profiles, generations and a config, with a
dozen commands to look at each. nix-trek takes you through all of it on one
screen. What's installed, and who asked for it? What did that update
change, and what will the next one? Why is this still here? Where did my
disk go?

```sh
nix run github:fernando-villalba/nix-trek/v0.1.0
```

![nix-trek in 18 seconds: the whole system on one screen, why a package is still installed and every root that keeps it, and a cleanup that shows its commands before it runs](docs/demo/hero.gif)

[The full tour](docs/demo/demo.gif) (74 seconds) adds search by command,
the Nix command behind every page, and where the space went.

## Why nix-trek

- 🔭 **Every part of the system in one app.** Five pages (home,
  installed, generations, space and config), each a key away, and home
  sums them all up.
- 📖 **It teaches you Nix.** Every answer comes with the Nix command
  behind it (`c`), and `?` explains each page with your own numbers.
- 🛡️ **Read-only until you say so.** A cleanup shows every command and
  asks first ([safe to run](#safe-to-run)).
- ⚡ **Fast on big stores.** It opens a 44,000-path store in 0.14 s
  ([benchmarks](docs/benchmarks.md)).
- 🔧 **Scriptable.** Every page is also a command (`nix-trek status`,
  `why`, `cleanup`, …), and every command takes `--json`, for scripts,
  agents and status bars.

## The app

Every page, key and command is in [the guide](docs/guide.md).

**What did that update change?** `d` on one generation, then `d` on
another:

![Two generations compared: the packages added, with sizes, and the services and files in /etc that changed](docs/demo/compare.gif)

**What would an update bring?** Before you make it, with what it would
download, what it adds to the disk, and which of your packages change:

![An update's preview: 115 changes, what it downloads, the disk space after cleanup, and your packages' new versions](docs/demo/preview.gif)

**Clean up with care.** Old generations, grouped by what deleting them
would lose; tick them, and see every command before anything runs:

![Old generations grouped by what deleting them loses, ticked, then the cleanup's question with its commands](docs/demo/cleanup.gif)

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
few minutes, unless you [turn on its binary cache](docs/install.md#download-instead-of-building).
Installing this way needs `nix-command` and flakes turned on.

It runs on NixOS and Nix on any Linux (x86_64 and ARM), and on
Apple-silicon Macs. Some pages need NixOS:
[what works where](docs/install.md#where-it-runs).

## Safe to run

nix-trek only reads. It opens Nix's database read-only and asks Nix's own
commands for the rest. The one thing that changes anything is a cleanup
(`x` in the app, `nix-trek cleanup` on the command line): it shows every
`nix` command it will run, and runs nothing until you say yes. nix-trek
never writes to the store or its database itself. See
[SECURITY.md](SECURITY.md) for exactly what a cleanup runs.

It uses the network only when you ask for something that needs it, such
as searching nixpkgs: [what goes over the network](docs/guide.md#what-goes-over-the-network).

What it keeps is in `~/.cache/nix-trek`: its last reading of your config,
so the config page opens at once, and the list of nixpkgs if you
downloaded it (about 13 MB). Your settings, if you made any, are in
`~/.config/nix-trek`. Delete both and nothing of nix-trek is left.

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

## Documentation

| | |
|---|---|
| [Using nix-trek](docs/guide.md) | every page, key and command; scripts and `--json`; settings |
| [Installing](docs/install.md) | every way to install it, the binary cache, and what works where |
| [JSON output](docs/json.md) | the contract for scripts and agents, field by field |
| [Benchmarks](docs/benchmarks.md) | against nix-tree, nix-tree-rs and Nix's own commands |
| [Questions people ask](docs/faq.md) | root, flakes, Home Manager, why its number differs from `du` |
| [Changelog](CHANGELOG.md) | what changed in each release |
| [Everything else](docs/README.md) | the design, the architecture and the roadmap |

nix-trek is young (0.x): if something looks wrong, or a question you have
about your system isn't answered, please
[open an issue](https://github.com/fernando-villalba/nix-trek/issues).

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). How it's built, with AI, and what
that means for contributions: [AI.md](AI.md).

## License

[MIT](LICENSE)
