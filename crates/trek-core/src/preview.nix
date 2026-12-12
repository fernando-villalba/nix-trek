# The packages a NixOS config gives, with whichever nixpkgs it is evaluated
# against, and what NixOS has to say about it. Builds nothing. `update.rs`
# runs it and reads the JSON.
#
# `host`: which of a flake's machines; then this is a function of its
# nixosConfigurations, read as a rebuild reads them, without --impure.
# `null`: configuration.nix and channels.
# `exact`: `host` was given. If not, it's the host's name, and a flake with
# one machine means that one.
# `checks`: what NixOS checks before it builds a system. Asking can fail
# where the rest doesn't.
# `whole`: everything a rebuild would change, rather than packages alone.
{
  host,
  exact,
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
  # A package whose name has no version, such as a wrapper made with
  # symlinkJoin ("chromium-libsecret"), is named with the version of what
  # it wraps; failing that, with its store path's hash after a `#`, so
  # that a change inside it is still a change.
  versionOf = p: attempt "" (builtins.parseDrvName p.name).version;
  named =
    p:
    let
      wrapped = attempt [ ] (p.paths or [ ]) ++ (if p ? unwrapped then [ p.unwrapped ] else [ ]);
      # symlinkJoin keeps them as store paths, as strings.
      inner = builtins.filter (v: v != "") (
        map (
          q:
          if builtins.isAttrs q && q ? name then
            versionOf q
          else if builtins.isString q then
            attempt "" (builtins.parseDrvName (storeName (plain q))).version
          else
            ""
        ) wrapped
      );
      hash = attempt null (builtins.substring 11 8 (plain p.outPath));
    in
    if versionOf p != "" then
      p.name
    else if inner != [ ] then
      "${p.name}-${builtins.head inner}"
    else if hash != null then
      "${p.name}#${hash}"
    else
      p.name;
  names = builtins.concatMap (
    p:
    if whole && p ? outPath then
      [ (plain p.outPath) ]
    else if p ? name then
      [ (named p) ]
    else if builtins.isString p then
      [ (if whole then plain p else storeName (plain p)) ]
    else
      [ ]
  );
  # What an environment of these packages refers to, as `buildEnv` makes
  # it: the outputs it installs, and what they bring along
  # (propagated-user-env-packages). So the system that is running, whose
  # `sw` is read, is compared with the same kind of thing.
  installed =
    extra: packages:
    let
      # As buildEnv chooses: an extra output is any attribute of that
      # name, so python3's `doc` comes along too.
      outputs =
        p:
        (
          if !(p.outputSpecified or false) && p.meta.outputsToInstall or null != null then
            map (o: p.${o}) p.meta.outputsToInstall
          else
            [ p ]
        )
        ++ builtins.filter (x: x ? outPath) (map (o: p.${o} or null) extra);
      item = p: {
        key = plain p.outPath;
        inherit p;
      };
      derivations = builtins.filter (p: p ? outPath) packages;
      all = builtins.genericClosure {
        startSet = map item (builtins.concatMap outputs derivations);
        operator = x: map item (builtins.filter (q: q ? outPath) (x.p.propagatedUserEnvPkgs or [ ]));
      };
    in
    map (x: x.key) all ++ map plain (builtins.filter builtins.isString packages);
  # What switch-to-configuration does to each service of the config that
  # changes, by unit name, as it reads the unit: reloads it, leaves it
  # running, or restarts it. null: no telling.
  services =
    config:
    let
      yes = v: builtins.elem v [
        true
        "true"
        "yes"
        "on"
        "1"
      ];
      onChange =
        s:
        if s.reloadIfChanged or false then
          "reload"
        else if
          !(s.restartIfChanged or true)
          || yes (s.unitConfig.RefuseManualStop or false)
          || yes (s.unitConfig.X-OnlyManualStart or false)
        then
          "nothing"
        else
          "restart";
      all = builtins.listToAttrs (
        map (n: {
          name = "${n}.service";
          value = onChange config.systemd.services.${n};
        }) (builtins.attrNames config.systemd.services)
      );
    in
    attempt null (builtins.deepSeq all all);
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
      packages =
        if whole then
          installed config.environment.extraOutputsToInstall config.environment.systemPackages
        else
          names config.environment.systemPackages;
      # Home Manager with `useUserPackages` gives each of its users one
      # package of them all (`home-manager-path`): what's in it counts.
      user_packages =
        builtins.concatMap (
          u:
          let
            packages = builtins.filter (p: (p.name or "") != "home-manager-path") (u.packages or [ ]);
          in
          if !(u.enable or true) then
            [ ]
          else if whole then
            installed config.environment.extraOutputsToInstall packages
          else
            names packages
        ) (builtins.attrValues config.users.users)
        ++ attempt [ ] (
          if config.home-manager.useUserPackages or false then
            builtins.concatMap (
              h:
              if whole then
                installed (h.home.extraOutputsToInstall or [ ]) h.home.packages
              else
                names h.home.packages
            ) (builtins.attrValues config.home-manager.users)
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
            # The system's packages, all in one: the same path, the same
            # packages.
            path = attempt null (plain config.system.path.outPath);
            # What of a package `sw` links: one with none of it is in no
            # system's `sw`.
            links = attempt [ ] config.environment.pathsToLink;
            services = services config;
            # One switched off is linked to /dev/null, as on a built system.
            units = builtins.mapAttrs (
              _: u: if u.enable or true then attempt "" (plain u.unit.outPath) else "/dev/null"
            ) config.systemd.units;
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
