# What each file of a NixOS config sets. Evaluated read-only: it builds
# nothing. Prints JSON; `config.rs` reads it.
#
# NixOS merges every file into one set of options, and what came from where
# is lost. So this reads your own files again, one by one, the way NixOS
# does, and stops there: looking at every option there is fails on some
# machine or other.
let
  env = builtins.getEnv;
  dir = env "NIX_TREK_CONFIG_DIR";
  host = env "NIX_TREK_CONFIG_NAME";
  # Whether to look at what options come to. A config can have one that
  # breaks when looked at; the rest works without.
  values = env "NIX_TREK_VALUES" != "";
  # Whether to look for modules written straight into flake.nix.
  inline = url != "" && env "NIX_TREK_INLINE" != "";

  attempt =
    default: x:
    let
      r = builtins.tryEval x;
    in
    if r.success then r.value else default;

  # The flake as Nix resolves its folder: in Git, only what Git knows.
  url = env "NIX_TREK_FLAKE_URL";
  flake = builtins.getFlake url;
  machines = flake.nixosConfigurations or (throw "${dir}/flake.nix has no nixosConfigurations");
  names = builtins.attrNames machines;
  start =
    if env "NIXOS_CONFIG" != "" then
      /. + env "NIXOS_CONFIG"
    else
      attempt /etc/nixos/configuration.nix <nixos-config>;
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
  nixos =
    if url == "" then
      import <nixpkgs/nixos/lib/eval-config.nix> {
        system = builtins.currentSystem;
        modules = [ start ];
      }
    else
      machines.${machine};

  inherit (nixos) options pkgs;
  inherit (pkgs) lib;
  plain = s: builtins.unsafeDiscardStringContext (toString s);
  nixpkgs = plain pkgs.path;

  # --- your files -------------------------------------------------------------

  within = folder: f: lib.hasPrefix "${folder}/" f;
  root = if url == "" then "" else plain flake.sourceInfo.outPath;
  # Some flake libraries (snowfall-lib) read a copy of your flake's folder,
  # named after the first: `<hash>-<its name>`. Its files go by their names
  # in the first.
  ours =
    f:
    let
      copy = builtins.match "/nix/store/[0-9a-z]{32}-${lib.escapeRegex (baseNameOf root)}(/.*)" f;
    in
    if root != "" && copy != null then root + builtins.head copy else f;
  mine =
    f:
    if url != "" then
      within root (ours f)
    else
      within "" f
      && !within "/nix/store" f
      && !within "/nix/var" f
      && !within nixpkgs f
      && !within "${nixpkgs}/nixos" f;
  unique = builtins.foldl' (l: f: if builtins.elem f l then l else l ++ [ f ]) [ ];
  file = f: if builtins.pathExists "${f}/default.nix" then "${f}/default.nix" else f;

  # --- what a file says ---------------------------------------------------------

  body =
    m:
    if m ? config || m ? options then
      m.config or { }
    else
      removeAttrs m [
        "imports"
        "_file"
        "key"
        "disabledModules"
        "freeformType"
        "_class"
        "meta"
      ];

  # Modules without a file of their own have to be caught where they are
  # handed over: in flake.nix, to a `nixosSystem` that only says what it was
  # given.
  given =
    let
      caught =
        i:
        if i ? lib.nixosSystem then
          i
          // {
            lib = i.lib // {
              nixosSystem = given: { inherit given; };
            };
          }
        else
          i;
      outputs = (import "${flake}/flake.nix").outputs (
        builtins.mapAttrs (_: caught) flake.inputs // { self = flake; }
      );
      machines = outputs.nixosConfigurations or { };
      machine = machines.${host} or machines.${builtins.head (builtins.attrNames machines)} or { };
    in
    if inline then attempt null (machine.given or null) else null;

  # The file a module is written in, as Nix has it: a link followed.
  # `args` are what NixOS calls it with.
  writtenIn =
    args: m:
    let
      named = builtins.functionArgs m;
      names =
        if !builtins.isFunction m then
          m
        else if named != { } then
          named
        # `{ ... }:` or `_:` names nothing: what it gives is in the same file.
        else
          m args;
      places = map (n: builtins.unsafeGetAttrPos n names) (builtins.attrNames names);
      first = builtins.head places;
    in
    if !(builtins.isFunction m || builtins.isAttrs m) || places == [ ] || first == null then
      null
    else
      plain first.file;
  # The file of yours a module is written in; `null` for somebody else's.
  written =
    args: m:
    let
      f = writtenIn args m;
    in
    if f != null && mine f then ours f else null;
  # `as` is how it was written: the option it belongs to, whether an `if`
  # around it holds, and where in the file it is. `as.own` are the names
  # its file goes by: a line Nix gives in another file (a helper's, or one
  # it imports) isn't one of this file's.
  walk =
    as: path: opt: v:
    let
      type = v._type or "";
      isOption = as.option == null && (opt._type or "") == "option";
      here =
        if isOption then
          as
          // {
            option = path;
            type = attempt null (bare opt.type);
            about = meant opt path (attempt null (bare opt.type)) false;
          }
        else
          as;
      # Its keys are names somebody chose, not options: what NixOS says
      # the option's type is (`attrs`, `attrsOf`, not a submodule).
      ownKeys = attempt false (here.type != null && here.type.name != "submodule");
      said = {
        inherit path;
        inherit (here)
          option
          on
          force
          line
          ;
        # The option that says what it's for: its own, or one of its
        # option's submodule's; `null` when only its option is known.
        described_by =
          if here.about == null then
            null
          else if here.about.deeper then
            here.about.loc
          else
            here.option;
        sub = if here.about != null && here.about.deeper then here.about.opt else null;
      };
      leaf = [
        (
          said
          // {
            value = show v;
            # This line's own value is what the option is when nobody sets
            # it. Not a package: config.rs has those by `same_package`. Only
            # when what options come to is looked at: a default can take
            # something built first, which stops Nix outright.
            same =
              values && isOption && attempt false (!builtins.isAttrs v && opt ? default && v == opt.default);
          }
        )
      ];
      # Not one a package set or a module could be: those go on for ever.
      # Nor a flake's inputs handed on (`inherit inputs;`, or one of them):
      # one setting, not one for each. Where the keys are options
      # (`nix.registry.x = { flake = x; }`), each is a setting of its own.
      folder =
        builtins.isAttrs v
        && v != { }
        && !(v ? outPath)
        && !(v ? __functor)
        && !(v ? callPackage)
        && !(v ? extend)
        && builtins.length path < 12
        && builtins.length (builtins.attrNames v) < 200
        && !(
          ownKeys && builtins.all (x: attempt false ((x._type or "") == "flake")) (builtins.attrValues v)
        );
    in
    if !(attempt false (builtins.seq v true)) then
      [ (said // { value = unknown; }) ]
    else if
      path == [
        "home-manager"
        "users"
      ]
      && homes != { }
    then
      # They're read by themselves.
      [ ]
    else if !builtins.isAttrs v then
      leaf
    else if type == "if" then
      walk (as // { on = as.on && attempt true v.condition; }) path opt v.content
    else if type == "merge" then
      builtins.concatMap (walk as path opt) v.contents
    else if type == "override" then
      walk (as // { force = v.priority; }) path opt v.content
    else if type == "order" then
      walk as path opt v.content
    else if path == [ ] && v == { } then
      # A file that only brings in others.
      [ ]
    else if type != "" || !folder then
      leaf
    else
      builtins.concatMap (
        k:
        walk (
          here
          // {
            line =
              let
                at = builtins.unsafeGetAttrPos k v;
              in
              if at == null || !builtins.elem (ours (plain at.file)) as.own then here.line else at.line;
            type = inner here.type;
            about = below here.about k;
          }
        ) (path ++ [ k ]) (if here.option == null then opt.${k} or { } else { }) v.${k}
      ) (builtins.attrNames v);

  # What says what a value is for: `opt`, an option at `loc` (`<name>` for
  # the keys of an `attrsOf`), of type `t`, whose own options are `opts`.
  # `deeper` once it's one of a submodule's own options.
  meant = opt: loc: t: deeper: {
    inherit
      opt
      loc
      t
      deeper
      ;
    opts = if t == null then { } else attempt { } (t.getSubOptions loc);
  };
  # Under key `k`: an entry of an `attrsOf` is what its option is for; in a
  # submodule, the key is an option of its own. `null` when not known (a
  # freeform part).
  below =
    a: k:
    let
      o = a.opts.${k} or null;
    in
    if a == null || a.t == null then
      null
    else if builtins.elem (a.t.name or "") [
      "attrsOf"
      "lazyAttrsOf"
    ] then
      meant a.opt (a.loc ++ [ "<name>" ]) (attempt null (bare a.t.nestedTypes.elemType)) a.deeper
    else if attempt false ((o._type or "") == "option") then
      meant o (a.loc ++ [ k ]) (attempt null (bare o.type)) true
    else
      null;

  # --- values, as text -----------------------------------------------------------

  unknown = {
    kind = "unknown";
    text = "";
    items = [ ];
  };
  # Whole: Nix counts bytes, so cutting here could split a letter, and then
  # it can't write JSON at all. config.rs cuts it.
  cut = plain;
  one =
    v:
    attempt "…" (
      if v == null then
        "null"
      else if builtins.isBool v then
        (if v then "true" else "false")
      else if builtins.isString v || builtins.isPath v || builtins.isInt v || builtins.isFloat v then
        cut v
      else if builtins.isFunction v then
        "a function"
      else if builtins.isAttrs v && v ? name && v ? outPath then
        cut v.name
      else if builtins.isAttrs v && v ? outPath then
        cut v
      else if builtins.isList v then
        "a list of ${toString (builtins.length v)}"
      else if v ? kernel.name then
        cut v.kernel.name
      else if builtins.length (builtins.attrNames v) > 12 then
        "a set of ${toString (builtins.length (builtins.attrNames v))}"
      else
        "{ ${cut (toString (builtins.attrNames v))} }"
    );
  show =
    v:
    attempt unknown (
      if builtins.isList v then
        {
          kind = "list";
          text = toString (builtins.length v);
          items = map one (lib.take 60 v);
        }
      else
        {
          kind =
            if builtins.isAttrs v then
              (if v ? outPath then "package" else "set")
            else if builtins.isFunction v then
              "function"
            else
              builtins.typeOf v;
          text = one v;
          items = [ ];
        }
    );

  # --- what NixOS says of an option -------------------------------------------------

  # A definition that adds nothing: `optionals false [ … ]`.
  nothing =
    depth: v:
    let
      type = v._type or "";
    in
    if !builtins.isAttrs v then
      v == [ ]
    else if type == "if" then
      !v.condition || nothing depth v.content
    else if type == "merge" then
      builtins.all (nothing depth) v.contents
    else if type == "override" || type == "order" then
      nothing depth v.content
    else
      type == ""
      && !(v ? outPath)
      && depth > 0
      && builtins.length (builtins.attrNames v) < 20
      && builtins.all (k: nothing (depth - 1) v.${k}) (builtins.attrNames v);
  doc = d: if builtins.isString d then d else d.text or "";
  # A type without what only says it may be null, or must be set once: what
  # its values are.
  bare =
    t: if builtins.elem (t.name or "") [ "nullOr" "unique" ] then bare t.nestedTypes.elemType else t;
  # The type of what is under one of a value's keys, when it can be told:
  # `attrsOf`'s elements, and more of the same in a value that isn't made of
  # options (`attrs`). A submodule's would take its options, not looked up.
  inner =
    t:
    if t == null || attempt true (t.name == "submodule") then
      null
    else
      attempt null (bare (t.nestedTypes.elemType or t));
  # --- one lot of modules ---------------------------------------------------------

  # What is yours of NixOS's modules, or of Home Manager's for one person.
  # `from` is what evaluating them gave, `given` are those without a file
  # that it can't tell of, and `home` is whose they are.
  scan =
    {
      from,
      given,
      home,
    }:
    let
      inherit (from) options;
      # A module in `disabledModules` counts for nothing, nor do its imports.
      flat =
        g: if g.disabled or false then [ ] else [ (plain g.key) ] ++ builtins.concatMap flat g.imports;
      all = builtins.concatMap flat (
        from.graph or (throw "this needs the nixpkgs of NixOS 25.11 or newer")
      );
      # One without a file goes by the file that brings it in: "x.nix:anon-1".
      hasFile = f: builtins.match ".*:anon-[0-9]+" f == null;
      files = unique (map (f: file (ours f)) (builtins.filter (f: mine f && hasFile f) all));
      # As NixOS calls them: with the lib the config was made with (an
      # extended one too), and Home Manager's own pkgs when it has one.
      args = {
        inherit pkgs;
        lib = from.lib or lib;
        modulesPath = "${nixpkgs}/nixos/modules";
      }
      // (from._module.args or { })
      // (from._module.specialArgs or { })
        // {
          inherit (from) config options;
        };
      module = it: if builtins.isFunction it || it ? __functor then it args else it;
      # Those in a list of modules, and in theirs.
      loose =
        list:
        builtins.concatMap (
          m:
          let
            f = attempt null (written args m);
            it = module m;
          in
          if f != null then
            [
              {
                file = f;
                own = [ f ];
                module = it;
                # Nix takes it for a part of the file that hands it over.
                sure = false;
              }
            ]
            ++ loose (it.imports or [ ])
          # Somebody else's wrapper around one (`importApply`,
          # `setDefaultModuleLocation`, flake-parts' modules) may bring in
          # one of yours. Only a set, or a function that asks for nothing, is
          # looked into: one asking for what it isn't given stops Nix
          # outright, which can't be caught.
          else if
            attempt false (
              builtins.isAttrs m && !(m ? __functor)
              || builtins.isFunction m && builtins.functionArgs m == { }
            )
          then
            loose (attempt [ ] (it.imports or [ ]))
          else
            [ ]
        ) list;
      modules =
        builtins.concatMap (
          f:
          let
            raw = import (/. + f);
            it = module raw;
          in
          [
            {
              file = f;
              # By the name NixOS has it, and by where it really is.
              own = [
                f
                (attempt null (writtenIn args raw))
              ];
              module = it;
              sure = true;
            }
          ]
          ++ loose (it.imports or [ ])
        ) files
        ++ loose given;

      prefix = if home == null then "" else "home-manager.users.${home}.";
      named = p: if p == null then null else lib.showOption p;
      about =
        path:
        let
          o = lib.attrByPath path { } options;
          simple = v: builtins.isBool v || builtins.isInt v || builtins.isString v || v == null;
        in
        {
          name = prefix + lib.showOption path;
          description = attempt "" (plain (doc (o.description or "")));
          type = attempt "" (plain (o.type.description or ""));
          # For a package that's nearly always said, but often only to name it.
          computed =
            o ? defaultText
            && !(
              attempt false ((o.type.name or "") == "package")
              && attempt false (builtins.match ".*config[.].*" (plain (doc o.defaultText)) == null)
            );
          default =
            let
              # What it works out to on this machine, if that says something.
              real = if values && o ? default then show o.default else unknown;
              clear =
                !(builtins.elem real.kind [
                  "unknown"
                  "set"
                  "function"
                ])
                && !within "/nix/store" real.text;
            in
            # Not looked at when what options come to isn't: a default can
            # take something built first, which stops Nix outright.
            if clear || !(o ? defaultText) then
              (if real == unknown then null else real)
            else
              attempt null {
                kind = "text";
                text = cut (doc o.defaultText);
                items = [ ];
              };
          # The switch above it that is off: `services.nginx.enable`. Not one
          # as broad as `xdg.enable`: half of what's under it works without.
          off =
            let
              switch = n: lib.take n path ++ [ "enable" ];
              isOff =
                p:
                let
                  e = lib.attrByPath p { } options;
                in
                p != path && (e._type or "") == "option" && attempt false (e.value == false);
              all = map switch (lib.reverseList (lib.range 2 (builtins.length path - 1)));
            in
            if values then attempt null (named (lib.findFirst isOff null all)) else null;
          value = if values then attempt null (if simple o.value then show o.value else null) else null;
          files =
            if values then
              attempt [ ] (
                map (d: ours (plain d.file)) (
                  builtins.filter (d: mine (plain d.file) || !attempt false (nothing 3 d.value)) o.definitionsWithLocations
                )
              )
            else
              [ ];
          # How hard those that win insist: 50 for `mkForce`.
          highest = if values then attempt null o.highestPrio else null;
          # The package it is anyway.
          same_package =
            values
            && o ? default
            && attempt false (o.value ? outPath && o.default ? outPath && plain o.value.outPath == plain o.default.outPath);
          declared = attempt [ ] (map plain o.declarations);
        };

      set = map (m: {
        inherit (m) file;
        settings =
          map
            (
              s:
              s
              // {
                name = lib.showOption s.path;
                option = if s.option == null then null else lib.showOption s.option;
                described_by = if s.described_by == null then null else lib.showOption s.described_by;
                inherit home;
                inherit (m) sure;
                at = s.option;
              }
            )
            (
              walk {
                inherit (m) own;
                option = null;
                on = true;
                force = null;
                line = null;
                type = null;
                about = null;
              } [ ] options (body m.module)
            );
      }) modules;
    in
    {
      files = map (
        f:
        f
        // {
          settings = map (
            s:
            removeAttrs s [
              "path"
              "at"
              "sub"
            ]
          ) f.settings;
        }
      ) set;
      options =
        map about (
          unique (builtins.filter (p: p != null) (builtins.concatMap (f: map (s: s.at) f.settings) set))
        )
        # A submodule's own options, by what they're for alone.
        ++ builtins.attrValues (
          builtins.listToAttrs (
            map (s: {
              name = s.described_by;
              value = {
                name = prefix + s.described_by;
                description = attempt "" (plain (doc (s.sub.description or "")));
                type = attempt "" (plain (s.sub.type.description or ""));
                files = [ ];
                declared = attempt [ ] (map plain s.sub.declarations);
              };
            }) (builtins.filter (s: s.sub != null) (builtins.concatMap (f: f.settings) set))
          )
        );
    };

  # Home Manager as a part of NixOS: each person's own lot.
  people = options.home-manager.users or { };
  homes = if env "NIX_TREK_HOME" != "" then attempt { } (people.valueMeta.attrs or { }) else { };
  lots = [
    (scan {
      from = nixos;
      given = if given == null then [ ] else given.modules or [ ];
      home = null;
    })
  ]
  ++ map (
    who:
    scan {
      from = homes.${who}.configuration;
      given = builtins.concatMap (d: if d.value ? ${who} then [ d.value.${who} ] else [ ]) (
        attempt [ ] people.definitionsWithLocations
      );
      home = who;
    }
  ) (builtins.filter (who: homes.${who} ? configuration) (builtins.attrNames homes));
in
{
  inherit root nixpkgs machine;
  missed_inline = url != "" && given == null;
  home_manager = options ? home-manager;
  missed_home =
    options ? home-manager && homes == { } && attempt true (nixos.config.home-manager.users != { });
  files = builtins.concatMap (l: l.files) lots;
  options = builtins.concatMap (l: l.options) lots;
}
