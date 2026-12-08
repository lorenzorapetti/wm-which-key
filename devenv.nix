{pkgs, ...}: let
  # Only read for its dependency lists, never built here. Read through
  # passthru.deps, not the derivation's own inputs, which would put
  # nixpkgs' rustc and cargo in the shell next to the pinned toolchain.
  inherit (pkgs.callPackage ./nix/package.nix {}) deps;
in {
  languages.rust = {
    enable = true;
    # Resolved through rust-overlay.
    toolchainFile = ./rust-toolchain.toml;
  };

  packages = deps.nativeBuildInputs ++ deps.buildInputs;

  enterTest = "cargo test";
}
