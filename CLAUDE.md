# nix-trek

A query engine for Nix systems with two faces: a TUI and a CLI (`--json`,
`--watch`). The product design is `DESIGN.md`; read it before building.

## Files

- `~/repos/ai-memory/nix-trek/project.md` (private repo): live state, rules
  the user set and the release plan, shared across machines. Read it at the
  start; update and push it when a rule or the plan changes.

- `DESIGN.md`: the product. Change it when a decision changes.
- `wtf-nix.md`: the master list of Nix confusions, the tool's test corpus.
  Sessions in `~/repos/learn-nix` append to it while teaching. Keep its
  format: one `##` entry per confusion, dated, with "In fairness" where there
  is a counter-argument.

## Machines

| Machine | Use | Rules |
|---|---|---|
| `nix-trek` VM (OrbStack) | build, test, gc, delete generations, seed fake history | anything goes; sees this repo at `/mnt/mac/Users/fernandovillalba/repos/nix-trek`; run with `orb -m nix-trek` |
| Mac (plain Nix 2.35) | editing; checking the Mac build | read-only against its store; never change `nix.conf` or system Nix setup |
| `nix-tutorial` VM | the learner's course machine | **read-only; never gc, delete generations or install anything** |

- The `nix-trek` VM's `/etc/nixos/configuration.nix` was edited for
  development (flakes, git, sqlite); the original is `configuration.nix.orig`.
- `nixos-rebuild switch` there exits 4 because `sys-kernel-debug.mount`
  can't mount in a container. Harmless; the switch still applies.

## Rules

- The tool never writes to the Nix store or its database. Reads come from
  SQLite read-only; every change goes through `nix` commands.
- Performance budgets in `DESIGN.md` are requirements, not goals.
