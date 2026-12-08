# Map: wm-which-key v1

Label: wayfinder:map

## Destination

A v1 spec for **wm-which-key**, ready to hand off for implementation. wm-which-key is a Rust daemon that shows a passive layer-shell Popup listing the Hints of the active compositor Submap, on Hyprland and Umbriel.

## Notes

- Domain: Wayland desktop tooling. Language: Rust. Inspiration: https://github.com/MaxVerevkin/wlr-which-key (but it grabs the keyboard; we don't).
- Vocabulary lives in `GLOSSARY.md` (Submap, Popup, Hint). Consult `mattpocock-skills:domain-modeling` when terms shift.
- Standing decisions from charting:
  - The compositor owns Submaps, keys and actions. wm-which-key never grabs input or runs commands (Popup has no keyboard interactivity).
  - Long-lived daemon started from compositor config, one IPC event subscription.
  - Hints come from the compositor's binds, plus an optional override layer (relabel / hide).
  - Popup appears after a configurable delay (default ~300 ms, 0 = instant), on the focused output, positioned by anchor + margins (one global setting).
  - Hints that enter a child Submap are marked `+`; plain exit binds (Escape / reset) are hidden by default, with an option to show them.
  - Binds are re-read on compositor config reload.
  - Config is TOML at `~/.config/wm-which-key/config.toml`; the theme is fully configurable (font family/size, border radius/colour/width, padding, background, font colour, etc.).
- Research findings live on `research/<name>` branches (never merged), pointed to from each ticket.

## Decisions so far

- [Hyprland IPC](issues/01-hyprland-ipc.md): sockets give submap/reload/focus events and bind descriptions; 0.57 hides submap targets; skip hyprland-rs, write our own client.
- [Umbriel IPC](issues/02-umbriel-ipc.md): stacked Submaps with a submap event and focused output, but no bind listing, descriptions or reload event; no crate.
- [Popup render stack](issues/03-popup-render-stack.md): SCTK + pangocairo recommended over pure-Rust tiny-skia + cosmic-text; output fixed per surface.

## Not yet specified

- Following the Noctalia colour scheme / theme automatically.
- Multi-monitor edge cases (focus moves while the Popup is shown; output hot-plug).
- Packaging: Nix flake, home-manager module.
- Whether the Popup shows a breadcrumb of nested Submaps (Umbriel nests Submaps as a stack; Hyprland does not).
- Filing upstream requests (Hyprland: submap target in `binds -j`; Umbriel: keybinds query, reload event, descriptions) and how the spec tracks them.

## Out of scope

- Grabbing the keyboard or executing commands (wlr-which-key's model).
- Compositors other than Hyprland and Umbriel in v1 (sway, niri, …).
