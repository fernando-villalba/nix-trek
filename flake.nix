{
  description = "nix-trek: see how your Nix system fits together: what is on it, why, and what changed";

  # No nixConfig offering nix-trek.cachix.org: Nix would ask four questions
  # on every `nix run`, and an untrusted user's yes doesn't count anyway.
  # docs/install.md says how an admin turns the cache on.

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs = { self, nixpkgs }:
    let
      systems = [ "aarch64-darwin" "aarch64-linux" "x86_64-linux" ];
      inherit (builtins.fromTOML (builtins.readFile ./Cargo.toml)) workspace;
      forAll = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
      nixTrek = pkgs: pkgs.rustPlatform.buildRustPackage {
        pname = "nix-trek";
        inherit (workspace.package) version;
        # Only what the build reads: a change to the docs, pictures or
        # scripts is no reason to build again.
        src = pkgs.lib.fileset.toSource {
          root = ./.;
          fileset = pkgs.lib.fileset.unions [ ./Cargo.toml ./Cargo.lock ./crates ];
        };
        cargoLock.lockFile = ./Cargo.lock;
        # nixpkgs' Rust builder makes rusqlite link nixpkgs' SQLite rather
        # than the copy Cargo.toml bundles, so the build needs it here.
        # Static builds use the bundled copy: nixpkgs' static SQLite needs
        # libm, which that link never passes, and as an input it would
        # stay in the package's closure for nothing.
        buildInputs = pkgs.lib.optional (!pkgs.stdenv.hostPlatform.isStatic) pkgs.sqlite;
        preBuild = pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isStatic ''
          export LIBSQLITE3_SYS_USE_PKG_CONFIG=0
        '';
        # The tests start these, as nix-trek does on a machine.
        nativeCheckInputs = [ pkgs.git pkgs.ps ];
        # Notes of a cleanup go only in a home of your own: the sandbox's
        # HOME is none.
        preCheck = ''
          export HOME="$TMPDIR/home"
          mkdir -p "$HOME"
        '';
        meta = {
          description = "See how your Nix system fits together: what is on it, why, and what changed";
          license = pkgs.lib.licenses.mit;
          mainProgram = "nix-trek";
        };
      };
    in
    {
      packages = forAll (pkgs: rec {
        default = nixTrek pkgs;
        # The same, built sooner: for a slow machine, or a quick look.
        quick = default.overrideAttrs {
          doCheck = false;
          CARGO_PROFILE_RELEASE_LTO = "off";
          CARGO_PROFILE_RELEASE_CODEGEN_UNITS = "16";
        };
      } // nixpkgs.lib.optionalAttrs pkgs.stdenv.hostPlatform.isLinux {
        # One file with nothing to load, for musl systems or to copy.
        static = nixTrek pkgs.pkgsStatic;
      });

      # Plain `nix flake check` builds the package, and so runs its tests.
      checks = forAll (pkgs: {
        default = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
      });

      devShells = forAll (pkgs: {
        default = pkgs.mkShell {
          packages = with pkgs; [ cargo rustc clippy rustfmt rust-analyzer shellcheck python3 ];
          shellHook = ''
            # The dev VM sees this repo through a shared folder. Building there
            # into ./target would fight the Mac's build, so Linux gets its own,
            # unless you've chosen one.
            if [ "$(uname -s)" = Linux ]; then
              export CARGO_TARGET_DIR="''${CARGO_TARGET_DIR:-$HOME/.cache/nix-trek-dev/target}"
            fi
          '';
        };
      });
    };
}
