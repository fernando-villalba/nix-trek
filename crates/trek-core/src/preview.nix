# The packages a NixOS config gives, with whichever nixpkgs it is evaluated
# against. Builds nothing. For a flake this is a function of its
# nixosConfigurations. `update.rs` runs it and reads the JSON.
let
  host = builtins.getEnv "NIX_TREK_CONFIG_NAME";
  attempt =
    default: x:
    let
      r = builtins.tryEval x;
    in
    if r.success then r.value else default;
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
      packages = builtins.concatMap (p: if p ? name then [ p.name ] else [ ]) (
        config.environment.systemPackages
      );
    };
  pick =
    machines:
    let
      names = builtins.attrNames machines;
    in
    if machines ? ${host} then
      look host machines.${host}
    else if builtins.length names == 1 then
      look (builtins.head names) machines.${builtins.head names}
    else
      throw "flake.nix has no configuration called `${host}' (it has: ${toString names})";
in
if builtins.getEnv "NIX_TREK_CONFIG_DIR" == "" then
  look null (import <nixpkgs/nixos> { })
else
  pick
