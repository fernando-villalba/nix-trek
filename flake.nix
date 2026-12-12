{
  description = "nix-trek: see what is on your Nix system, why it is there, and what changes if you remove it";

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
            description = "See what is on your Nix system, why it is there, and what changes if you remove it";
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

      devShells = forAll (pkgs: {
        default = pkgs.mkShell {
          packages = with pkgs; [ cargo rustc clippy rustfmt rust-analyzer ];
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
