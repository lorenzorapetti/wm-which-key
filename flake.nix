{
  description = "wm-which-key — a which-key Popup for compositor Binds";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    systems.url = "github:nix-systems/default-linux";
    rust-overlay.url = "github:oxalica/rust-overlay";
    rust-overlay.inputs.nixpkgs.follows = "nixpkgs";
  };

  outputs = {
    self,
    nixpkgs,
    systems,
    rust-overlay,
  }: let
    forEachSystem = f:
      nixpkgs.lib.genAttrs (import systems) (system:
        f (import nixpkgs {
          inherit system;
          overlays = [rust-overlay.overlays.default];
        }));
  in {
    # The dev shell lives in devenv.nix; this flake is for installing the program.
    packages = forEachSystem (pkgs: let
      # The toolchain pinned by rust-toolchain.toml, as in the dev shell.
      toolchain = pkgs.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml;
    in {
      wm-which-key = pkgs.callPackage ./nix/package.nix {
        rustPlatform = pkgs.makeRustPlatform {
          cargo = toolchain;
          rustc = toolchain;
        };
      };
      default = self.packages.${pkgs.stdenv.hostPlatform.system}.wm-which-key;
    });

    apps = forEachSystem (pkgs: {
      default = {
        type = "app";
        meta.description = "Run wm-which-key";
        program = pkgs.lib.getExe self.packages.${pkgs.stdenv.hostPlatform.system}.wm-which-key;
      };
    });

    formatter = forEachSystem (pkgs: pkgs.alejandra);
  };
}
