# Who asked for each package in a NixOS config. Evaluated read-only: it
# builds nothing. Prints JSON; `installed.rs` reads it.
let
  env = builtins.getEnv;
  dir = env "NIX_TREK_CONFIG_DIR";
  host = env "NIX_TREK_CONFIG_NAME";
  # The flake as Nix resolves its folder: in Git, only what Git knows.
  url = env "NIX_TREK_FLAKE_URL";
  flake = builtins.getFlake url;
  machines = flake.nixosConfigurations or (throw "${dir}/flake.nix has no nixosConfigurations");
  names = builtins.attrNames machines;
  # Which of the flake's machines: the one named, or the host's; with no
  # name given, a flake with one machine means that one.
  machine =
    if url == "" then
      null
    else if machines ? ${host} then
      host
    else if env "NIX_TREK_CONFIG_EXACT" == "" && builtins.length names == 1 then
      builtins.head names
    else
      throw "${dir}/flake.nix has no configuration called `${host}' (it has: ${toString names})";
  nixos = if url == "" then import <nixpkgs/nixos> { } else machines.${machine};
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

  # Whether an option is on. One nobody set has no value to look at: an old
  # name for another option aborts when asked for it, which `tryEval`
  # can't catch.
  on = v: attempt false (v.isDefined && v.value == true);
  hidden = v: attempt false ((v.visible or true) == false);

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
          && on v
        then
          [
            {
              option = builtins.concatStringsSep "." here;
              declared = map plain v.declarations;
              files = map plain v.files;
              # On for everybody, whoever else says so.
              always = !(v ? defaultText) && attempt false ((v.default or false) == true);
              # Not in the manual: an old name for another option, mostly.
              hidden = hidden v;
            }
          ]
        else
          [ ]
      else
        walk modules here v
    ) (builtins.attrNames set);

  # A feature can be spread over several modules, with one switch for all of
  # them in only one (the firewall; PipeWire's wireplumber). The others' own
  # options are then all in the folder that the switch is in.
  above =
    modules:
    let
      collect =
        path: set:
        builtins.concatMap (
          n:
          let
            v = attempt null set.${n};
          in
          if !builtins.isAttrs v then
            [ ]
          else if (v._type or "") == "option" then
            # An old name can be anywhere: it says nothing of the folder.
            if hidden v then
              [ ]
            else
              map (f: {
                file = plain f;
                folder = path;
              }) (builtins.filter (f: modules ? ${plain f}) v.declarations)
          else
            collect (path ++ [ n ]) v
        ) (builtins.attrNames set);
      take = n: l: builtins.genList (builtins.elemAt l) n;
      # As far as two paths are the same.
      common =
        a: b:
        let
          most = if builtins.length a < builtins.length b then builtins.length a else builtins.length b;
          same =
            n: if n < most && builtins.elemAt a n == builtins.elemAt b n then same (n + 1) else n;
        in
        take (same 0) a;
      # The nearest that somebody turned on: what is only so by default goes
      # by the file that has the default. Not one as broad as `nix.enable`.
      find =
        file: folder:
        if builtins.length folder < 2 then
          [ ]
        else
          let
            s = builtins.foldl' (s: k: attempt { } (s.${k} or { })) options folder;
            v = attempt { } (s.enable or { });
          in
          if (v._type or "") == "option" && on v && builtins.any (f: !(builtins.elem f v.declarations)) v.files then
            [
              {
                option = builtins.concatStringsSep "." (folder ++ [ "enable" ]);
                declared = [ file ];
                files = map plain v.files;
                always = !(v ? defaultText) && attempt false ((v.default or false) == true);
                above = true;
              }
            ]
          else
            find file (take (builtins.length folder - 1) folder);
      folders = builtins.groupBy (x: x.file) (collect [ ] options);
    in
    builtins.concatMap (
      file:
      let
        all = map (x: x.folder) folders.${file};
      in
      find file (builtins.foldl' common (builtins.head all) all)
    ) (builtins.attrNames folders);

  # One module can turn another on. Those that did count as well.
  switches =
    let
      of = modules: walk modules [ ] options ++ above modules;
      named = map (f: {
        name = f;
        value = true;
      });
    in
    of (modules // builtins.listToAttrs (named (builtins.concatMap (s: s.files) (of modules))));

  # A package and what comes along with it: its manual can be one of its own.
  extra = attempt [ ] config.environment.extraOutputsToInstall;
  all =
    p:
    [ (plain p.outPath) ]
    ++ builtins.concatMap (
      o: attempt [ ] (if p ? ${o} && p.${o} ? outPath then [ (plain p.${o}.outPath) ] else [ ])
    ) extra;
  # NixOS also takes a store path, given as a string.
  paths = builtins.concatMap (
    p:
    if p ? outPath then
      all p
    else if builtins.isString p then
      [ (plain p) ]
    else
      [ ]
  );

  # Each user's packages (`users.users.<name>.packages`), with the file that
  # lists them. Only those written as they are: in an `mkIf` or the like,
  # whose they are takes merging to tell.
  plainSet = v: builtins.isAttrs v && !(v ? _type);
  users = builtins.concatMap (
    d:
    builtins.concatMap (
      user:
      let
        u = attempt null d.value.${user};
      in
      if plainSet u && attempt false (builtins.isList (u.packages or null)) then
        [
          {
            inherit user;
            file = plain d.file;
            paths = paths u.packages;
          }
        ]
      else
        [ ]
    ) (if attempt false (plainSet d.value) then builtins.attrNames d.value else [ ])
  ) (attempt [ ] options.users.users.definitionsWithLocations);

  # The specialisation running now, if one is (`specialisation.<name>`):
  # what is running is that. Only its config can be read, not who set
  # what: what it adds goes by the file that makes it.
  special = env "NIX_TREK_SPECIALISATION";
  spec =
    if special != "" && attempt false ((config.specialisation or { }) ? ${special}) then
      config.specialisation.${special}.configuration
    else
      null;
  making = builtins.filter (d: attempt false (plainSet d.value && d.value ? ${special})) (
    attempt [ ] options.specialisation.definitionsWithLocations
  );
in
{
  system_path = plain (if spec == null then config else spec).system.path.outPath;
  specialisation =
    if spec == null then
      null
    else
      {
        name = special;
        file = if making == [ ] then null else plain (builtins.head making).file;
        paths = paths spec.environment.systemPackages;
      };
  # The folder NixOS's own modules are in. `<nixpkgs/nixos>` uses its
  # nixpkgs's, whatever pkgs `nixpkgs.pkgs` gives; a machine made by
  # `nixosSystem` hands it over as `modulesPath`. Any other goes by where
  # NixOS declares the packages option: `config/system-path.nix`, one
  # folder down.
  nixos_modules = plain (
    if url == "" then
      <nixpkgs/nixos/modules>
    else
      nixos._module.specialArgs.modulesPath
        or (dirOf (dirOf (builtins.head options.environment.systemPackages.declarations)))
  );
  source = if url == "" then null else plain flake.sourceInfo.outPath;
  packages = map (d: {
    file = plain d.file;
    paths = paths d.value;
  }) defs;
  inherit users machine;
  switches = if env "NIX_TREK_SWITCHES" == "" then [ ] else switches;
}
