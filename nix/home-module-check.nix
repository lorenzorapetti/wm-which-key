# Evaluates homeModules.default through home-manager's own modules and
# checks what it writes: the config.toml and the systemd user unit.
{
  lib,
  runCommand,
  writeText,
  python3,
  home-manager,
  pkgs,
  module,
  package,
}: let
  # The home-manager config of a user who enables the program, with the
  # home-manager module `extra` on top.
  eval = extra:
    (home-manager.lib.homeManagerConfiguration {
      inherit pkgs;
      modules = [
        module
        {
          home = {
            username = "test";
            homeDirectory = "/home/test";
            stateVersion = "25.11";
          };
          programs.wm-which-key.enable = true;
        }
        extra
      ];
    }).config;

  settings = {
    general = {
      backend = "umbriel";
      anchor = "bottom-left";
      margin.bottom = 40;
    };
    theme.font_size = 13;
    submap.resize."SUPER+H".label = "Grow";
  };
  withSettings = eval {programs.wm-which-key = {inherit settings;};};
  # In another session target, to show the unit follows it.
  noSettings = eval {wayland.systemd.target = "hyprland-session.target";};
  noService = eval {
    programs.wm-which-key = {
      inherit settings;
      systemd.enable = false;
    };
  };

  # The same settings, written by hand.
  expected = writeText "expected.toml" ''
    [general]
    backend = "umbriel"
    anchor = "bottom-left"
    margin = { bottom = 40 }

    [theme]
    font_size = 13

    [submap.resize]
    "SUPER+H" = { label = "Grow" }
  '';

  configFile = hm: hm.xdg.configFile."wm-which-key/config.toml".source;
  unit = hm: hm.xdg.configFile."systemd/user/wm-which-key.service".source;
in
  assert lib.assertMsg (withSettings.programs.wm-which-key.package.outPath == package.outPath)
  "the package defaults to the flake's";
  assert lib.assertMsg (!(noSettings.xdg.configFile ? "wm-which-key/config.toml"))
  "empty settings write no config.toml";
  assert lib.assertMsg (!(noService.xdg.configFile ? "systemd/user/wm-which-key.service"))
  "systemd.enable = false installs no unit";
  assert lib.assertMsg (noService.xdg.configFile ? "wm-which-key/config.toml")
  "systemd.enable = false still writes the config.toml";
    runCommand "home-module-check" {nativeBuildInputs = [python3];} ''
      set -eu

      python3 - ${configFile withSettings} ${expected} <<'EOF'
      import sys, tomllib
      written, expected = (tomllib.load(open(p, "rb")) for p in sys.argv[1:])
      assert written == expected, f"config.toml: {written} != {expected}"
      EOF

      has() {
        grep -qxF "$2" "$1" || { echo "$1 lacks: $2"; cat "$1"; exit 1; }
      }
      lacks() {
        if grep -q "$2" "$1"; then echo "$1 has: $2"; cat "$1"; exit 1; fi
      }

      unit=${unit withSettings}
      has $unit "ExecStart=${lib.getExe package} --config /home/test/.config/wm-which-key/config.toml"
      has $unit "WantedBy=graphical-session.target"
      has $unit "PartOf=graphical-session.target"
      has $unit "After=graphical-session.target"
      has $unit "Restart=on-failure"
      has $unit "RestartSec=2"
      has $unit "X-Restart-Triggers=${configFile withSettings}"

      unit=${unit noSettings}
      has $unit "WantedBy=hyprland-session.target"
      has $unit "PartOf=hyprland-session.target"
      has $unit "After=hyprland-session.target"
      # No config.toml to restart on.
      lacks $unit "X-Restart-Triggers"

      touch $out
    ''
