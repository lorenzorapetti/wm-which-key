{
  lib,
  rustPlatform,
  pkg-config,
  cairo,
  pango,
  glib,
}: let
  cargoToml = lib.importTOML ../Cargo.toml;

  # The one list of what the build needs. devenv.nix reads it through
  # passthru.deps, so the dev shell and the package can't drift apart.
  deps = {
    nativeBuildInputs = [
      pkg-config
    ];

    # The popup's render stack: pangocairo links cairo, pango and glib.
    buildInputs = [
      cairo
      pango
      glib
    ];
  };
in
  rustPlatform.buildRustPackage {
    pname = cargoToml.package.name;
    inherit (cargoToml.package) version;

    src = lib.fileset.toSource {
      root = ../.;
      fileset = lib.fileset.unions [
        ../Cargo.toml
        ../Cargo.lock
        ../src
      ];
    };

    cargoLock.lockFile = ../Cargo.lock;

    inherit (deps) nativeBuildInputs buildInputs;

    # The lists as written: the derivation's own nativeBuildInputs also
    # carries buildRustPackage's hooks, nixpkgs' rustc and cargo.
    passthru = {inherit deps;};

    meta = {
      mainProgram = cargoToml.package.name;
      platforms = lib.platforms.linux;
    };
  }
