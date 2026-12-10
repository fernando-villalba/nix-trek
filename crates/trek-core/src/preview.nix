# The packages a NixOS config gives, with whichever nixpkgs it is evaluated
# against, and what NixOS has to say about it. Builds nothing. For a flake
# this is a function of its nixosConfigurations. `update.rs` runs it and
# reads the JSON.
let
  host = builtins.getEnv "NIX_TREK_CONFIG_NAME";
  # What NixOS checks before it builds a system. Asking can fail where the
  # rest doesn't.
  checks = builtins.getEnv "NIX_TREK_CHECKS" != "";
  attempt =
    default: x:
    let
      r = builtins.tryEval x;
    in
    if r.success then r.value else default;
  names = builtins.concatMap (p: if p ? name then [ p.name ] else [ ]);
  look =
    machine:
    { config, ... }:
    {
      inherit machine;
      version = config.system.nixos.version;
      # A container runs its host's kernel.
      kernel = attempt null (
        if config.boot.isContainer or false || !(config.boot.kernel.enable or true) then
          null
        else
          config.boot.kernelPackages.kernel.version
      );
      packages = names config.environment.systemPackages;
      user_packages = builtins.concatMap (u: if u.enable or true then names (u.packages or [ ]) else [ ]) (
        builtins.attrValues config.users.users
      );
      warnings = if checks then map toString config.warnings else [ ];
      problems =
        if checks then
          map (a: toString a.message) (builtins.filter (a: !a.assertion) config.assertions)
        else
          [ ];
    };
  pick =
    machines:
    let
      all = builtins.attrNames machines;
    in
    if machines ? ${host} then
      look host machines.${host}
    else if builtins.length all == 1 then
      look (builtins.head all) machines.${builtins.head all}
    else
      throw "flake.nix has no configuration called `${host}' (it has: ${toString all})";
in
if builtins.getEnv "NIX_TREK_CONFIG_DIR" == "" then look null (import <nixpkgs/nixos> { }) else pick
