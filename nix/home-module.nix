# programs.wm-which-key: writes config.toml from `settings` and runs the
# daemon as a systemd user service of the graphical session. The flake
# passes itself in, for the default package.
self: {
  config,
  lib,
  pkgs,
  ...
}: let
  cfg = config.programs.wm-which-key;
  # No settings, no config.toml: the daemon keeps its defaults.
  hasSettings = cfg.settings != {};
  toml = pkgs.formats.toml {};
  configFile = toml.generate "wm-which-key-config.toml" cfg.settings;
  # Where the daemon reads it: passed with --config, since the service may
  # not see the session's XDG_CONFIG_HOME.
  configPath = "${config.xdg.configHome}/wm-which-key/config.toml";
  target = config.wayland.systemd.target;
in {
  options.programs.wm-which-key = {
    enable = lib.mkEnableOption "wm-which-key, a which-key Popup for compositor Binds";

    package = lib.mkOption {
      type = lib.types.package;
      default = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
      defaultText = lib.literalExpression "wm-which-key.packages.\${pkgs.stdenv.hostPlatform.system}.default";
      description = "The wm-which-key package to use.";
    };

    settings = lib.mkOption {
      inherit (toml) type;
      default = {};
      example = lib.literalExpression ''
        {
          general.anchor = "bottom-left";
          theme.font_size = 13;
          submap.resize."SUPER+H".label = "Grow";
        }
      '';
      description = ''
        The contents of `config.toml`. Nothing is written when empty, so
        the daemon uses its defaults. The settings are not checked at build
        time: the daemon reports mistakes when it starts.
      '';
    };

    systemd.enable =
      lib.mkEnableOption "the systemd user service that runs the daemon in the graphical session"
      // {default = true;};
  };

  config = lib.mkIf cfg.enable (lib.mkMerge [
    {
      home.packages = [cfg.package];
      xdg.configFile."wm-which-key/config.toml" = lib.mkIf hasSettings {
        source = configFile;
      };
    }

    (lib.mkIf cfg.systemd.enable {
      systemd.user.services.wm-which-key = {
        Unit = {
          Description = "wm-which-key, a which-key Popup for compositor Binds";
          PartOf = [target];
          After = [target];
          # Restart on `home-manager switch` when the settings change.
          X-Restart-Triggers = lib.optional hasSettings configFile;
        };
        Service = {
          ExecStart = "${lib.getExe cfg.package} --config ${configPath}";
          Restart = "on-failure";
          RestartSec = 2;
        };
        Install.WantedBy = [target];
      };
    })
  ]);
}
