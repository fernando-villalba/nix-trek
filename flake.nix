{
  description = "nix-trek: see how your Nix system fits together: what is on it, why, and what changed";

  # Builds CI made, for `nix run github:…`: Nix asks before using them, and
  # only a trusted user's yes counts (README, "Download instead of
  # building"). CI fills it from main.
  nixConfig = {
    extra-substituters = [ "https://nix-trek.cachix.org" ];
    extra-trusted-public-keys = [ "nix-trek.cachix.org-1:gznyNUBLXBUn/RR4YMUE+8zLLnS+kVDPoWKhGXFsiuI=" ];
  };

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs = { self, nixpkgs }:
    let
      systems = [ "aarch64-darwin" "aarch64-linux" "x86_64-linux" ];
      inherit (builtins.fromTOML (builtins.readFile ./Cargo.toml)) workspace;
      forAll = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
    in
    {
      packages = forAll (pkgs: rec {
        default = pkgs.rustPlatform.buildRustPackage {
          pname = "nix-trek";
          inherit (workspace.package) version;
          # Only what the build reads: a change to the docs, pictures or
          # scripts is no reason to build again.
          src = pkgs.lib.fileset.toSource {
            root = ./.;
            fileset = pkgs.lib.fileset.unions [ ./Cargo.toml ./Cargo.lock ./crates ];
          };
          cargoLock.lockFile = ./Cargo.lock;
          # rusqlite bundles SQLite, but on some platforms the build links the
          # system library anyway; provide it so the sandboxed build finds one.
          buildInputs = [ pkgs.sqlite ];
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
        # The same, built sooner: for a slow machine, or a quick look.
        quick = default.overrideAttrs {
          doCheck = false;
          CARGO_PROFILE_RELEASE_LTO = "off";
          CARGO_PROFILE_RELEASE_CODEGEN_UNITS = "16";
        };
      });

      # Plain `nix flake check` builds the package, and so runs its tests.
      checks = forAll (pkgs: {
        default = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
      });

      devShells = forAll (pkgs: {
        default = pkgs.mkShell {
          packages = with pkgs; [ cargo rustc clippy rustfmt rust-analyzer shellcheck ];
          shellHook = ''
            # The dev VM sees this repo through a shared folder. Building there
            # into ./target would fight the Mac's build, so Linux gets its own,
            # unless you've chosen one.
            if [ "$(uname -s)" = Linux ]; then
              export CARGO_TARGET_DIR="''${CARGO_TARGET_DIR:-$HOME/.cache/nix-trek/target}"
            fi
          '';
        };
      });
    };
}
