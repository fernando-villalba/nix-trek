# Installing nix-trek

Where nix-trek runs and what it can do on each system is [below](#where-it-runs).

## The latest release

Without installing it:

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

## Download instead of building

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

## The newest commit

The newest commit on main, with whatever has landed since the release:

```sh
nix run github:fernando-villalba/nix-trek
```

## A quicker build

On a slow machine, `nix run github:fernando-villalba/nix-trek#quick` builds
sooner (no link-time optimisation, tests skipped).

## A static build (Linux)

`nix build github:fernando-villalba/nix-trek#static` makes one file that
loads no libraries, linked with musl: for musl systems, or to copy to
another machine with Nix.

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
