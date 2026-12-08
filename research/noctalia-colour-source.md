# Research: Noctalia as a colour source for the Popup

Ticket: [10-noctalia-colour-source](../.scratch/wm-which-key/issues/10-noctalia-colour-source.md)
Date: 2026-12-08. Vocabulary follows [GLOSSARY.md](../GLOSSARY.md) (Popup, Submap, Breadcrumb).
Target keys: the `[theme]` section of [06-config-schema](../.scratch/wm-which-key/issues/06-config-schema.md).

## Question

How does Noctalia publish its active colour scheme to other programs (path,
format, roles), does it include fonts or a corner radius, does it change at
runtime, how can a client notice, and is there a documented way for a
third-party app to register a template? How is Noctalia configured in `~/nix`?

## Sources and versions examined

| Thing | Version / commit |
|---|---|
| Noctalia (`noctalia-dev/noctalia`, formerly `noctalia-shell`; C++ rewrite, v5) | `VERSION` 5.7.0, `main` at `6465dad` (2026-12-08) |
| Noctalia pinned in `~/nix/flake.lock` (`cachix` branch) | `2ca5899`, `VERSION` 5.7.0 |
| noctalia-docs (source of docs.noctalia.dev) | `3d60414` (2026-12-08) |
| community-templates | `db1ae4b` |
| User config | `~/nix/modules/desktop/noctalia.nix`, `~/nix/modules/themes/catppuccin.nix` (read-only) |

Docs links below point at the docs repo source; the same pages are served at
`https://docs.noctalia.dev/noctalia/<path>/`.

## 1. There is no canonical "current colours" file

Noctalia v5 does **not** write a shell-wide `colors.json` that any app can
read. The palette lives inside the running shell; other programs get colours
only through **templates** that Noctalia renders into files it is told about.

- The theme docs list the palette sources (`builtin`, `wallpaper`,
  `community`, `custom`) and no output file
  ([theming/index.mdx](https://github.com/noctalia-dev/noctalia-docs/blob/3d604141d2c583747d6dd9748626882f4e10aff4/src/content/docs/noctalia/theming/index.mdx)).
- `grep colors.json` over `src/` hits only the Pywalfox/Firefox code, where a
  *community template* writes a Pywal-style `colors.json` for the browser
  extension ([firefox_theme.cpp L98](https://github.com/noctalia-dev/noctalia/blob/6465dad5b0eaf93e0c3f7150446a0994469ecdb8/src/theme/firefox_theme/firefox_theme.cpp#L98),
  [app-theming.mdx "Firefox"](https://github.com/noctalia-dev/noctalia-docs/blob/3d604141d2c583747d6dd9748626882f4e10aff4/src/content/docs/noctalia/theming/app-theming.mdx)).
- The Material `mPrimary` / `mSurface` / `mOnSurface` keys are the **v4 /
  palette format 1** spelling. Format 2 (current) uses snake_case role names;
  format-1 files are still read for input only
  ([theming/palette.mdx "Palette JSON"](https://github.com/noctalia-dev/noctalia-docs/blob/3d604141d2c583747d6dd9748626882f4e10aff4/src/content/docs/noctalia/theming/palette.mdx)).
- IPC can report *which* palette is active, not its colours:
  `noctalia msg color-scheme-get` prints e.g. `builtin Catppuccin`;
  `theme-mode-get` prints `dark`/`light`
  ([ipc/media-and-ui.mdx "Theme"](https://github.com/noctalia-dev/noctalia-docs/blob/3d604141d2c583747d6dd9748626882f4e10aff4/src/content/docs/noctalia/ipc/media-and-ui.mdx)). The `noctalia
  theme` CLI generates a palette from an image or a JSON file; it does not
  query the running shell ([schema_theme.h](https://github.com/noctalia-dev/noctalia/blob/6465dad5b0eaf93e0c3f7150446a0994469ecdb8/src/cli/schema_theme.h)).
- IPC is request/response over a Unix stream socket; there is no event
  subscription ([ipc_service.cpp L74](https://github.com/noctalia-dev/noctalia/blob/6465dad5b0eaf93e0c3f7150446a0994469ecdb8/src/ipc/ipc_service.cpp#L74), no
  subscribe/stream command in [schema_msg.h](https://github.com/noctalia-dev/noctalia/blob/6465dad5b0eaf93e0c3f7150446a0994469ecdb8/src/cli/schema_msg.h)).

## 2. Templates: the supported way out

Source: [theming/templates.mdx](https://github.com/noctalia-dev/noctalia-docs/blob/3d604141d2c583747d6dd9748626882f4e10aff4/src/content/docs/noctalia/theming/templates.mdx),
[theming/app-theming.mdx](https://github.com/noctalia-dev/noctalia-docs/blob/3d604141d2c583747d6dd9748626882f4e10aff4/src/content/docs/noctalia/theming/app-theming.mdx).

Three kinds, all rendered by the same `TemplateEngine`:

| Kind | Where declared | Fit for wm-which-key |
|---|---|---|
| Built-in | shipped in [`assets/templates/builtin.toml`](https://github.com/noctalia-dev/noctalia/blob/6465dad5b0eaf93e0c3f7150446a0994469ecdb8/assets/templates/builtin.toml), opt in via `theme.templates.builtin_ids` | Only by upstreaming into Noctalia (Luciole and Umbriel are built-ins). |
| Community | PR to [noctalia-dev/community-templates](https://github.com/noctalia-dev/community-templates/blob/db1ae4b1fcab96dbe4d54949ea3948a365c75dd5/README.md): one dir per app with `template.toml` (`[catalog.<id>]` + `[templates.<id>]`), input file, optional hooks, required README; served from `api.noctalia.dev/templates`, user opts in via `community_ids` | The documented "third-party registration" route. Needs network unless cached; user must enable `enable_community_templates`. |
| User | `[theme.templates.user.<id>]` in Noctalia's own config: `input_path`, `output_path`, optional `post_hook`, `hook_async`, `requires_path`, `input_path_modes`, `enabled`… | Works today, no upstream; can be declared from Home Manager (section 5). |

Template syntax: `{{ colors.<role>.<mode>.<format> }}` with mode `default`
(= current `[theme].mode`), `dark` or `light`, and formats `hex`
(`#rrggbb`), `hex_stripped`, `rgba`, `alpha`, etc. Filters such as
`set_alpha 0.9`, `lighten 10` chain with `|`. Blocks use `<* *>`, **not**
matugen/Tera `{% %}`; matugen templates are not interchangeable. Also
available: `{{ mode }}`, `{{ image }}` (wallpaper path), `{{ config_dir }}`.

### Colour roles

Template `colors` exposes the full Material 3 token set (48 tokens: `primary`,
`on_primary`, `*_container`, `secondary*`, `tertiary*`, `error*`,
`surface`, `on_surface`, `surface_variant`, `on_surface_variant`,
`surface_container_{lowest,low,,high,highest}`, `outline`,
`outline_variant`, `shadow`, `scrim`, `inverse_*`, `background`,
`on_background`, `*_fixed*`) plus `hover`/`on_hover`, 22
`terminal_*` tokens (ANSI 16 + fg/bg/cursor/selection), tonal palettes
`palettes.<family>.<0-100>`, and user `custom_colors` expanded into
`<name>` / `on_<name>` / `<name>_container` roles
([templates.mdx "Available Color Tokens", "Terminal Tokens", "Custom Colors"](https://github.com/noctalia-dev/noctalia-docs/blob/3d604141d2c583747d6dd9748626882f4e10aff4/src/content/docs/noctalia/theming/templates.mdx)).
Every palette source provides them: built-in/custom palettes set 16 roles and
the rest are derived; wallpaper palettes come from the M3 scheme
([palette.mdx "Color Roles"](https://github.com/noctalia-dev/noctalia-docs/blob/3d604141d2c583747d6dd9748626882f4e10aff4/src/content/docs/noctalia/theming/palette.mdx)).

Example, the user's current rendered Luciole template
(`~/.config/luciole/colors.toml`, builtin Catppuccin, dark): `surface
#1e1e2e`, `on_surface #cdd6f4`, `on_surface_variant #a3b4eb`, `primary
#cba6f7`, `secondary #fab387`, `tertiary #94e2d5`, `error #f38ba8`,
`surface_container #313244`, `outline_variant #4c4f69`.

### Fonts and corner radius: not in the palette

Templates carry colours only; the engine's special values are `mode`,
`image`, `closest_color`, `config_dir`, `config_file`
([template_engine.cpp L1005-1011](https://github.com/noctalia-dev/noctalia/blob/6465dad5b0eaf93e0c3f7150446a0994469ecdb8/src/theme/template_engine.cpp#L1005-L1011)).
Fonts and radius are ordinary shell config:

- `shell.font_family`: a family name, empty = system font
  ([configuration/appearance.mdx](https://github.com/noctalia-dev/noctalia-docs/blob/3d604141d2c583747d6dd9748626882f4e10aff4/src/content/docs/noctalia/configuration/appearance.mdx),
  [config_types.h L1339](https://github.com/noctalia-dev/noctalia/blob/6465dad5b0eaf93e0c3f7150446a0994469ecdb8/src/config/config_types.h#L1339)).
- `shell.corner_radius_scale`: a unitless multiplier 0–2 (default 1), not a
  pixel radius ([ranges.h L22](https://github.com/noctalia-dev/noctalia/blob/6465dad5b0eaf93e0c3f7150446a0994469ecdb8/src/config/schema/ranges.h#L22)).

Both can be read with `noctalia msg config-get shell.font_family`
([ipc/shell.mdx](https://github.com/noctalia-dev/noctalia-docs/blob/3d604141d2c583747d6dd9748626882f4e10aff4/src/content/docs/noctalia/ipc/shell.mdx)), but there is no change event for
them. A radius in pixels would have to be our own guess times the scale.

## 3. Runtime changes and how a client notices

The palette changes live: Settings edits, edits to `~/.config/noctalia/*.toml`,
`color-scheme-set`, a light/dark switch (`theme-mode-toggle/set`, or
`mode = "auto"` following sunrise/sunset), and, with `source = "wallpaper"`,
every default-wallpaper change ([theming/index.mdx](https://github.com/noctalia-dev/noctalia-docs/blob/3d604141d2c583747d6dd9748626882f4e10aff4/src/content/docs/noctalia/theming/index.mdx)).
Templates always render `[theme].mode`, never `shell_mode`
([app-theming.mdx](https://github.com/noctalia-dev/noctalia-docs/blob/3d604141d2c583747d6dd9748626882f4e10aff4/src/content/docs/noctalia/theming/app-theming.mdx)).

On each change Noctalia re-renders enabled templates:

- **File rewrite**: written to a temp file next to the target, synced, then
  atomically renamed over it; unchanged output is not rewritten
  ([templates.mdx "Writing output files", "File Rendering"](https://github.com/noctalia-dev/noctalia-docs/blob/3d604141d2c583747d6dd9748626882f4e10aff4/src/content/docs/noctalia/theming/templates.mdx)).
  So an inotify watcher must watch the **directory** (`IN_MOVED_TO` /
  `IN_CLOSE_WRITE` on the file name), not the file's inode. Luciole and
  Umbriel both work this way ("reloads automatically when it changes";
  [templates/official/luciole.mdx](https://github.com/noctalia-dev/noctalia-docs/blob/3d604141d2c583747d6dd9748626882f4e10aff4/src/content/docs/noctalia/templates/official/luciole.mdx),
  [templates/official/umbriel.mdx](https://github.com/noctalia-dev/noctalia-docs/blob/3d604141d2c583747d6dd9748626882f4e10aff4/src/content/docs/noctalia/templates/official/umbriel.mdx)).
- **Per-template `post_hook`**: a shell command run after the entry renders,
  but only when an output changed (skips on unchanged re-apply at startup;
  [template_engine.cpp L1909-1910](https://github.com/noctalia-dev/noctalia/blob/6465dad5b0eaf93e0c3f7150446a0994469ecdb8/src/theme/template_engine.cpp#L1909-L1910)).
  Async by default, max 4 concurrently; `hook_async = false` serialises it.
  On wallpaper change templates apply after the wallpaper transition.
- **Global `[hooks]`**: `colors_changed` (after the palette resolves) and
  `theme_mode_changed` (with `NOCTALIA_THEME_MODE`) run shell commands
  ([automation/hooks.mdx](https://github.com/noctalia-dev/noctalia-docs/blob/3d604141d2c583747d6dd9748626882f4e10aff4/src/content/docs/noctalia/automation/hooks.mdx),
  [application_services.cpp L779-809](https://github.com/noctalia-dev/noctalia/blob/6465dad5b0eaf93e0c3f7150446a0994469ecdb8/src/app/application_services.cpp#L779-L809)).
  These carry no colours, so they only help as a "re-read now" nudge.
- `noctalia msg templates-apply` forces a re-render (hooks run again).

## 4. Mapping onto the `[theme]` keys

A proposal using roles every palette source fills; the prototype defaults are
Catppuccin Mocha, so with `builtin = "Catppuccin"` the result is close to
today's look.

| wm-which-key key | Noctalia role | Catppuccin (dark) |
|---|---|---|
| `background` | `surface` | #1e1e2e |
| `foreground` | `on_surface` | #cdd6f4 |
| `dim_color` | `on_surface_variant` | #a3b4eb |
| `border_color` | `outline_variant` | #4c4f69 |
| `submap_color` | `primary` | #cba6f7 |
| `exit_color` | `error` | #f38ba8 |
| `heading_color` | `tertiary` | #94e2d5 |
| `breadcrumb_active_bg` / `_fg` | `primary` / `on_primary` | #cba6f7 / #11111b |
| `keycap_bg` | `surface_container` | #313244 |
| `keycap_fg` | `secondary` | #fab387 |
| `keycap_border` | `outline_variant` | #4c4f69 |

`hex` gives `#rrggbb`, which the schema already accepts; for `#rrggbbaa` a
template can append `{{ colors.surface.default.hex | set_alpha 0.9 }}`-style
alpha or the alpha can stay a wm-which-key setting. `font_family` and
`border_radius`/`keycap_radius` have no palette source (section 2).

Example input file for a user template (Noctalia syntax), output a
`[theme]` fragment:

```toml
# Generated by Noctalia; do not edit.
[theme]
background = "{{ colors.surface.default.hex }}"
foreground = "{{ colors.on_surface.default.hex }}"
dim_color = "{{ colors.on_surface_variant.default.hex }}"
border_color = "{{ colors.outline_variant.default.hex }}"
submap_color = "{{ colors.primary.default.hex }}"
exit_color = "{{ colors.error.default.hex }}"
heading_color = "{{ colors.tertiary.default.hex }}"
breadcrumb_active_bg = "{{ colors.primary.default.hex }}"
breadcrumb_active_fg = "{{ colors.on_primary.default.hex }}"
keycap_bg = "{{ colors.surface_container.default.hex }}"
keycap_fg = "{{ colors.secondary.default.hex }}"
keycap_border = "{{ colors.outline_variant.default.hex }}"
```

## 5. The user's setup (`~/nix`)

- Noctalia comes from `github:noctalia-dev/noctalia/cachix` (`~/nix/flake.nix`
  L53), via the flake's `homeModules.default`, `programs.noctalia.settings`
  rendered to `~/.config/noctalia/config.toml` (a Nix-store symlink;
  [nix/home-module.nix L78-162](https://github.com/noctalia-dev/noctalia/blob/6465dad5b0eaf93e0c3f7150446a0994469ecdb8/nix/home-module.nix#L78-L162)). Runtime
  GUI changes go to `~/.local/state/noctalia/settings.toml` on top
  (currently only `theme_mode = "dark"` there).
- Theme (`~/nix/modules/themes/catppuccin.nix`): `source = "builtin"`,
  `builtin = "Catppuccin"`, `mode = "dark"`; templates: built-ins enabled with
  `builtin_ids = ["luciole"]` only, community templates off. No user
  templates, no `[hooks]` for colours (only `hooks.session_locked`).
- Font: `shell.font_family = osConfig.fonts.nerd`
  (`~/nix/modules/desktop/noctalia.nix`), so Nix already knows the family
  and can pass it to wm-which-key directly. `corner_radius_scale` is unset
  (1.0).
- Hyprland borders are themed separately from a hard-coded Catppuccin Lua
  file, not from Noctalia's Hyprland template.

So a wm-which-key Home Manager module (ticket 09) could add
`programs.noctalia.settings.theme.templates.user.wm-which-key = { input_path =
<store path of the template>; output_path = "$XDG_CONFIG_HOME/wm-which-key/noctalia.toml"; }`
when Noctalia is enabled. That stays declarative; Noctalia renders at runtime
into a writable file outside the store.

## Uncertain / not verified

- Not run live: no template was added and no theme switch was triggered on
  this machine; behaviour is from docs and source at `6465dad`.
- Whether a Nix-store `input_path` is accepted as-is (it should be, as an
  absolute path; relative paths resolve from the config dir).
- A user template that is declared but whose output dir is missing: the docs
  say parent dirs are created for single-app templates.
- Noctalia moves fast (5.x releases weekly); the role names changed in palette
  format 2 (`surface_variant`→`surface_container` for shell roles), though
  template tokens kept full Material names.
