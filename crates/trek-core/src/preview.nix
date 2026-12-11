# The packages a NixOS config gives, with whichever nixpkgs it is evaluated
# against, and what NixOS has to say about it. Builds nothing. `update.rs`
# runs it and reads the JSON.
#
# `host`: which of a flake's machines; then this is a function of its
# nixosConfigurations, read as a rebuild reads them, without --impure.
# `null`: configuration.nix and channels.
# `exact`: `host` was given. If not, it's the host's name, and a flake with
# one machine means that one.
# `special`: the specialisation running now, if one is (else `null`): what
# is running is that, so that's what is looked at.
# `checks`: what NixOS checks before it builds a system. Asking can fail
# where the rest doesn't.
# `whole`: everything a rebuild would change, rather than packages alone.
{
  host,
  exact,
  special,
  checks,
  whole,
}:
let
  attempt =
    default: x:
    let
      r = builtins.tryEval x;
    in
    if r.success then r.value else default;
  plain = s: builtins.unsafeDiscardStringContext "${s}";
  # NixOS also takes a store path, given as a string: its name is what
  # follows the hash.
  names = builtins.concatMap (
    p:
    if whole && p ? outPath then
      [ (plain p.outPath) ]
    else if p ? name then
      [ p.name ]
    else if builtins.isString p then
      [ (if whole then plain p else storeName (plain p)) ]
    else
      [ ]
  );
  storeName =
    p:
    let
      base = baseNameOf p;
    in
    builtins.substring 33 (builtins.stringLength base) base;
  problems =
    config:
    if checks then
      map (a: toString a.message) (builtins.filter (a: !a.assertion) config.assertions)
    else
      [ ];
  look =
    machine: m:
    let
      ofIt = special != null && attempt false ((m.config.specialisation or { }) ? ${special});
    in
    seen machine (if ofIt then { config = m.config.specialisation.${special}.configuration; } else m);
  seen =
    machine:
    { config, ... }:
    {
      inherit machine;
      # What `nixos-version` prints, when that's what it is compared with.
      version = if whole then config.system.nixos.label else config.system.nixos.version;
      # A container runs its host's kernel.
      kernel = attempt null (
        if config.boot.isContainer or false || !(config.boot.kernel.enable or true) then
          null
        else
          config.boot.kernelPackages.kernel.version
      );
      packages = names config.environment.systemPackages;
      # Home Manager with `useUserPackages` gives each of its users one
      # package of them all (`home-manager-path`): what's in it counts.
      user_packages =
        builtins.concatMap (
          u:
          if u.enable or true then
            names (builtins.filter (p: (p.name or "") != "home-manager-path") (u.packages or [ ]))
          else
            [ ]
        ) (builtins.attrValues config.users.users)
        ++ attempt [ ] (
          if config.home-manager.useUserPackages or false then
            builtins.concatMap (h: names h.home.packages) (builtins.attrValues config.home-manager.users)
          else
            [ ]
        );
      warnings = if checks then map toString config.warnings else [ ];
      problems = problems config;
      whole =
        if !whole then
          null
        else
          {
            # With a problem there is no telling.
            system =
              if checks && problems config == [ ] then plain config.system.build.toplevel.outPath else null;
            units = builtins.mapAttrs (_: u: attempt "" (plain u.unit.outPath)) config.systemd.units;
            files = builtins.listToAttrs (
              map (e: {
                name = plain e.target;
                value = attempt "" (plain e.source);
              }) (builtins.filter (e: e.enable) (builtins.attrValues config.environment.etc))
            );
          };
    };
  pick =
    machines:
    let
      all = builtins.attrNames machines;
    in
    if machines ? ${host} then
      look host machines.${host}
    else if !exact && builtins.length all == 1 then
      look (builtins.head all) machines.${builtins.head all}
    else
      throw "flake.nix has no configuration called `${host}' (it has: ${toString all})";
in
if host == null then look null (import <nixpkgs/nixos> { }) else pick
