# Who asked for each package in a NixOS config. Evaluated read-only: it
# builds nothing. Prints JSON; `installed.rs` reads it.
let
  env = builtins.getEnv;
  dir = env "NIX_TREK_CONFIG_DIR";
  host = env "NIX_TREK_CONFIG_NAME";
  flake = builtins.getFlake dir;
  machines = flake.nixosConfigurations or (throw "${dir}/flake.nix has no nixosConfigurations");
  names = builtins.attrNames machines;
  nixos =
    if dir == "" then
      import <nixpkgs/nixos> { }
    else if machines ? ${host} then
      machines.${host}
    else if builtins.length names == 1 then
      machines.${builtins.head names}
    else
      throw "${dir}/flake.nix has no configuration called `${host}' (it has: ${toString names})";
  inherit (nixos) options config;
  attempt =
    default: x:
    let
      r = builtins.tryEval x;
    in
    if r.success then r.value else default;
  plain = s: builtins.unsafeDiscardStringContext (toString s);

  defs = options.environment.systemPackages.definitionsWithLocations;
  modules = builtins.listToAttrs (
    map (d: {
      name = plain d.file;
      value = true;
    }) defs
  );

  # The `….enable` options that are on, of the modules that add packages, and
  # any other switch of theirs (some have no `enable`). Only those are looked
  # at: forcing just any option can fail.
  walk =
    modules: path: set:
    builtins.concatMap (
      n:
      let
        v = attempt null set.${n};
        here = path ++ [ n ];
      in
      if !builtins.isAttrs v then
        [ ]
      else if (v._type or "") == "option" then
        if
          (n == "enable" || attempt "" (v.type.name or "") == "bool")
          && builtins.any (f: modules ? ${plain f}) v.declarations
          && attempt false (v.value == true)
        then
          [
            {
              option = builtins.concatStringsSep "." here;
              declared = map plain v.declarations;
              files = map plain v.files;
              # On for everybody, whoever else says so.
              always = !(v ? defaultText) && attempt false ((v.default or false) == true);
            }
          ]
        else
          [ ]
      else
        walk modules here v
    ) (builtins.attrNames set);

  # One module can turn another on. Those that did count as well.
  switches =
    let
      named = map (f: {
        name = f;
        value = true;
      });
    in
    walk (modules // builtins.listToAttrs (named (builtins.concatMap (s: s.files) (walk modules [ ] options)))) [ ] options;

  # A package and what comes along with it: its manual can be one of its own.
  extra = attempt [ ] config.environment.extraOutputsToInstall;
  all =
    p:
    [ (plain p.outPath) ]
    ++ builtins.concatMap (
      o: attempt [ ] (if p ? ${o} && p.${o} ? outPath then [ (plain p.${o}.outPath) ] else [ ])
    ) extra;
in
{
  system_path = plain config.system.path.outPath;
  nixos_modules = plain (
    nixos._module.specialArgs.modulesPath or "${toString nixos.pkgs.path}/nixos/modules"
  );
  source = if dir == "" then null else plain flake.sourceInfo.outPath;
  packages = map (d: {
    file = plain d.file;
    paths = builtins.concatMap (p: if p ? outPath then all p else [ ]) d.value;
  }) defs;
  switches = if env "NIX_TREK_SWITCHES" == "" then [ ] else switches;
}
