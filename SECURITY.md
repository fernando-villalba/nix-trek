# Security

## Reporting a problem

Please report security problems privately, through GitHub:
[Report a vulnerability](https://github.com/fernando-villalba/nix-trek/security/advisories/new)
(the repository's Security tab, then "Report a vulnerability"). Don't open
a public issue for one.

Say what you found, how to reproduce it, and what nix-trek version and
system it was on (`nix-trek --version`, `nix --version`, NixOS or not).

## What a cleanup runs

Most of nix-trek only reads: the Nix database (opened read-only) and the
output of Nix's own commands. A cleanup is different. It deletes, and some
of it runs as root:

- `nix-env -p <profile> --delete-generations` for the generations you
  ticked, with `sudo` for a profile you don't own, such as the system's;
- `nix store gc` (or `nix-store --gc`), as you;
- on NixOS, `switch-to-configuration boot`, with `sudo`, so the boot menu
  stops listing deleted systems;
- `rm` on the links into the store you ticked, such as a project's `result`.

Every command is shown in full before it runs, and nothing runs until you
say yes (`--yes` skips the question on the command line). `--sudo` and the
app's "name hidden programs" also run `sudo nix-store --gc --print-roots`,
which reads, apart from what Nix does there itself: it removes root links
whose target is already gone.

So these count as security problems, and are worth reporting even if
you're not sure:

- a cleanup that deletes, or could delete, something you didn't tick, or
  runs a command it didn't show;
- anything that lets file names, store paths, a config, or other input
  from the machine change which command runs or what it's given;
- nix-trek itself writing to the store, its database, or files owned by
  root;
- anything that makes a cleanup run as root when it shouldn't.

## Supported versions

Only the latest commit on `main` gets fixes for now.
