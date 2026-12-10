{
  description = "nix-trek: see what is on your Nix system, why it is there, and what changes if you remove it";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs = { self, nixpkgs }:
    let
      systems = [ "aarch64-darwin" "x86_64-darwin" "aarch64-linux" "x86_64-linux" ];
      forAll = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
    in
    {
      packages = forAll (pkgs: {
        default = pkgs.rustPlatform.buildRustPackage {
          pname = "nix-trek";
          version = "0.1.0";
          src = pkgs.lib.cleanSource ./.;
          cargoLock.lockFile = ./Cargo.lock;
          # rusqlite bundles SQLite, but on some platforms the build links the
          # system library anyway; provide it so the sandboxed build finds one.
          buildInputs = [ pkgs.sqlite ];
          # Integration tests read the live Nix store; the build sandbox has none.
          doCheck = false;
          meta.mainProgram = "nix-trek";
        };
      });

      devShells = forAll (pkgs: {
        default = pkgs.mkShell {
          packages = with pkgs; [ cargo rustc clippy rustfmt rust-analyzer ];
          shellHook = ''
            # The dev VM sees this repo through a shared folder. Building there
            # into ./target would fight the Mac's build, so Linux gets its own.
            if [ "$(uname -s)" = Linux ]; then
              export CARGO_TARGET_DIR="$HOME/.cache/nix-trek/target"
            fi
          '';
        };
      });
    };
}
