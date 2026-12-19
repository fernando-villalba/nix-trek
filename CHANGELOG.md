# Changelog

What changed in each release of nix-trek, newest first. Versions follow
[semantic versioning](https://semver.org): while nix-trek is 0.x, a minor
version (0.2.0) adds something or may break a script, and a patch version
(0.1.1) only fixes or improves what's there. The JSON documents carry
their own `schema` number, which changes only when a field is renamed or
removed.

## [0.1.0] - 2026-12-19

The first release: one place to see what's on your Nix system, why it's
there, what changed, and what you could clean up, with the Nix command
behind every answer.

### Features

- **The app:** five pages (home, installed, generations, space, config)
  with a store map, an inspector for whatever is selected, and `?` to
  explain any page with your own numbers.
- **What's installed, and who asked for it:** on NixOS, each package is
  traced to the file or setting in your config that brings it, or to
  NixOS itself; profiles and Home Manager are listed too.
- **Why is it here:** every root that keeps a path, the shortest route
  from one, and what removing that root would free alone.
- **Generations:** what each one brought, comparing any two (or any two
  store paths), and the commands to go back.
- **Update preview (NixOS):** what an update or your own edits would
  change, what it would download, and roughly what it adds once old
  generations go, without building anything.
- **Cleanup:** choose generations, build results and garbage, see exactly
  what each frees and the `nix` commands it will run, and confirm; the
  boot menu is brought up to date after system generations go.
- **Search:** your store and all of nixpkgs, by name, command or purpose.
- **Every view as a command:** `status`, `installed`, `find`, `compare`,
  `preview`, `cleanup`, `roots`, `together`, `paths`, `why`, `needs`,
  `closure`, `impact`, `config` and `settings`, each with `--json` (a
  versioned contract, [docs/json.md](docs/json.md)) and plain
  tab-separated output when piped.
- **Fast on big stores:** it reads Nix's database directly, read-only; a
  store of 43,000 paths opens in about a tenth of a second.
- **Runs on** NixOS, macOS (plain Nix or nix-darwin) and Nix on other
  Linux; what each supports is in the README.
