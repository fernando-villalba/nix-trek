# Questions people ask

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
