# Research: Rust render stack for the Popup

Ticket: [03-popup-render-stack](../.scratch/wm-which-key/issues/03-popup-render-stack.md)
Date: 2026-12-08. Vocabulary follows [GLOSSARY.md](../GLOSSARY.md) (Popup, Hint, Submap).

## Question

Which Rust stack should draw a non-focusable layer-shell Popup (keyboard
interactivity none, anchor + margins, chosen output) with rounded corners,
borders, padding and good text rendering with a configurable font family/size?
How does wlr-which-key do it, and what are the trade-offs on dependencies,
HiDPI/fractional scaling and startup latency?

## Sources and versions examined

| Thing | Version / commit |
|---|---|
| wlr-which-key | 1.3.0, commit `f557084` (2026-11-30) |
| smithay-client-toolkit (SCTK) | 0.21.1 (crates.io), git `15dcc59` |
| wayland-client | 0.31.15 |
| wayrs-client / wayrs-utils | 1.3.1 / 0.17.2 |
| pangocairo / pango / cairo-rs | 0.22.9 / 0.22.9 / 0.22.11 |
| tiny-skia | 0.12.0 |
| cosmic-text | 0.19.0 (crates.io), git `b07cb90` |
| fontdb | 0.24.0, git `ecb707e` |
| wlr-layer-shell-unstable-v1 | wlr-protocols `1106a4a` (interface v5) |
| fractional-scale-v1 | wayland-protocols `309f384` |
| Hyprland | git `d3e41f9` (2026-12-08) |
| Umbriel | git `391da16` (2026-12-08) |

Versions are from the crates.io API (`max_stable_version`) on 2026-12-08.

## 1. What the Popup needs from Wayland

Everything comes from `wlr-layer-shell-unstable-v1`:

- **Keyboard interactivity `none` is the protocol default**: "the compositor
  should never assign it the keyboard focus. This is the default value, set for
  newly created layer shell surfaces" ([wlr-layer-shell xml L215-224](https://gitlab.freedesktop.org/wlroots/wlr-protocols/-/blob/1106a4a1c57562ddd438c547da4c0d6dc150d624/unstable/wlr-layer-shell-unstable-v1.xml#L215-224)).
  So the Popup needs no extra request; we can still call
  `set_keyboard_interactivity(None)` to say so explicitly.
- **Chosen output**: `get_layer_surface` takes a nullable `wl_output`. "You may
  pass NULL for output to allow the compositor to decide which output to use.
  Generally this will be the one that the user most recently interacted with"
  ([L56-58, L65](https://gitlab.freedesktop.org/wlroots/wlr-protocols/-/blob/1106a4a1c57562ddd438c547da4c0d6dc150d624/unstable/wlr-layer-shell-unstable-v1.xml#L39-69)). To pin the Popup to the focused output reported
  over IPC, pass that `wl_output`; the output is fixed at creation, so moving the
  Popup to another output means destroying and recreating the layer surface.
- **Anchor + margins + size**: `set_anchor`, `set_margin`, `set_size` ([L122-205](https://gitlab.freedesktop.org/wlroots/wlr-protocols/-/blob/1106a4a1c57562ddd438c547da4c0d6dc150d624/unstable/wlr-layer-shell-unstable-v1.xml#L122-205)).
- The client must make an initial commit without a buffer and wait for
  `configure` before attaching one ([L45-54](https://gitlab.freedesktop.org/wlroots/wlr-protocols/-/blob/1106a4a1c57562ddd438c547da4c0d6dc150d624/unstable/wlr-layer-shell-unstable-v1.xml#L45-54)).

Compositor support:

- **Hyprland** advertises `zwlr_layer_shell_v1` v5, `wp_viewporter` v1 and
  `wp_fractional_scale_manager_v1` v1
  ([ProtocolManager.cpp L172, L174, L201](https://github.com/hyprwm/Hyprland/blob/d3e41f9aff00790bed527929b1f6494374e0a67f/src/managers/ProtocolManager.cpp#L172-L201)),
  and sends `preferred_scale` as `round(scale * 120)`
  ([FractionalScale.cpp L80](https://github.com/hyprwm/Hyprland/blob/d3e41f9aff00790bed527929b1f6494374e0a67f/src/protocols/FractionalScale.cpp#L80)).
- **Umbriel** (wlroots-based) creates `wlr_layer_shell_v1` v4, `wlr_viewporter`
  and `wlr_fractional_scale_manager_v1` v1
  ([server.cpp L472-473, L594](https://github.com/noctalia-dev/umbriel/blob/391da163701401aecde16d0af65610069dd90aa4/src/server/server.cpp#L472-L594)), and
  notifies surfaces of the output scale
  ([output.cpp L1668](https://github.com/noctalia-dev/umbriel/blob/391da163701401aecde16d0af65610069dd90aa4/src/output/output.cpp#L1668)).
  Layer-shell v4 is enough: `none`, anchors, margins and output are all v1.

## 2. How wlr-which-key does it

**Stack: `wayrs-client` + `wayrs-protocols` + `wayrs-utils` (shm allocator) for
Wayland, and `pangocairo` (Cairo + Pango, system C libraries) for drawing.** It
does not use SCTK, tiny-skia or cosmic-text ([Cargo.toml](https://github.com/MaxVerevkin/wlr-which-key/blob/f557084a0cd0feaa5ac6038591ce331bd1b3bfce/Cargo.toml)).

- Surface setup: overlay layer, anchor, size, margins, then **`Exclusive`**
  keyboard interactivity because it grabs keys
  ([main.rs L83-119](https://github.com/MaxVerevkin/wlr-which-key/blob/f557084a0cd0feaa5ac6038591ce331bd1b3bfce/src/main.rs#L83-L119)). It passes `None` for the output
  (L101), so the compositor picks one. wm-which-key would differ here: `None`
  interactivity and an explicit output.
- Drawing: allocates an ARGB8888 shm buffer at `size * scale`, wraps it in a
  `cairo::ImageSurface::create_for_data_unsafe`, `cairo_ctx.scale(scale)`, and
  `set_buffer_scale(scale)` ([main.rs L231-260](https://github.com/MaxVerevkin/wlr-which-key/blob/f557084a0cd0feaa5ac6038591ce331bd1b3bfce/src/main.rs#L231-L260)).
- Rounded corners and border: four `cairo_ctx.arc` calls, `fill_preserve` with
  the background colour, `stroke` with the border colour and width
  ([main.rs L262-299](https://github.com/MaxVerevkin/wlr-which-key/blob/f557084a0cd0feaa5ac6038591ce331bd1b3bfce/src/main.rs#L262-L299)).
- Text: one `pango::Context` with a `pangocairo::FontMap`
  ([menu.rs L47-49](https://github.com/MaxVerevkin/wlr-which-key/blob/f557084a0cd0feaa5ac6038591ce331bd1b3bfce/src/menu.rs#L47-L49)); each label is a `pango::Layout`
  measured with `pixel_size()` and drawn with `pangocairo::functions::show_layout`
  ([text.rs L22-43](https://github.com/MaxVerevkin/wlr-which-key/blob/f557084a0cd0feaa5ac6038591ce331bd1b3bfce/src/text.rs#L22-L43)). The font is a Pango
  `FontDescription` string, default `"monospace 10"`
  ([config.rs L37-38](https://github.com/MaxVerevkin/wlr-which-key/blob/f557084a0cd0feaa5ac6038591ce331bd1b3bfce/src/config.rs#L37-L38), [config/font.rs](https://github.com/MaxVerevkin/wlr-which-key/blob/f557084a0cd0feaa5ac6038591ce331bd1b3bfce/src/config/font.rs)),
  so family, size, weight and style all come from one user string, and fontconfig
  resolves it.
- **Scaling is integer only**: it uses `wl_surface.preferred_buffer_scale` (wl_surface
  v6) or else the max `wl_output.scale` of the outputs it is on
  ([main.rs L220-229](https://github.com/MaxVerevkin/wlr-which-key/blob/f557084a0cd0feaa5ac6038591ce331bd1b3bfce/src/main.rs#L220-L229), [L445-481](https://github.com/MaxVerevkin/wlr-which-key/blob/f557084a0cd0feaa5ac6038591ce331bd1b3bfce/src/main.rs#L445-L481)).
  It does not bind `wp_fractional_scale_v1` or `wp_viewporter`. At 1.5x the
  compositor asks for buffer scale 2 and downsamples, which looks slightly soft.
- Redraws are throttled with a `wl_surface.frame` callback
  ([main.rs L201-218](https://github.com/MaxVerevkin/wlr-which-key/blob/f557084a0cd0feaa5ac6038591ce331bd1b3bfce/src/main.rs#L201-L218)).

## 3. Candidate stacks

### Wayland layer: SCTK vs wayrs

- **SCTK 0.21.1** (on `wayland-client` 0.31): the most used Rust Wayland client
  toolkit (about 89M downloads). It has a typed layer-shell wrapper:
  `LayerShell::create_layer_surface(.., output: Option<&WlOutput>)`, `set_anchor`,
  `set_margin`, `set_keyboard_interactivity`
  ([wlr_layer/mod.rs L46-L183](https://github.com/Smithay/client-toolkit/blob/15dcc59fcaeeae0dfd0a83e61801140eecbd4189/src/shell/wlr_layer/mod.rs#L46-L183)), an
  `OutputState` for output names/geometry, a `SlotPool` shm allocator
  ([examples/simple_layer.rs](https://github.com/Smithay/client-toolkit/blob/15dcc59fcaeeae0dfd0a83e61801140eecbd4189/examples/simple_layer.rs)), and
  calloop integration (default feature), which helps a daemon that must also watch
  an IPC socket and a show-delay timer.
  **Gap:** SCTK has no fractional-scale helper. `CompositorHandler::scale_factor_changed`
  passes an `i32` ([compositor.rs L27-32](https://github.com/Smithay/client-toolkit/blob/15dcc59fcaeeae0dfd0a83e61801140eecbd4189/src/compositor.rs#L27-L32)), and
  a grep of `src/` for "fractional" finds nothing. You bind
  `wp_fractional_scale_manager_v1` yourself from the re-exported
  `wayland-protocols` (staging feature is on in SCTK's own dependency,
  [Cargo.toml L29](https://github.com/Smithay/client-toolkit/blob/15dcc59fcaeeae0dfd0a83e61801140eecbd4189/Cargo.toml#L29)) and use `wp_viewporter`. The
  [image_viewporter example](https://github.com/Smithay/client-toolkit/blob/15dcc59fcaeeae0dfd0a83e61801140eecbd4189/examples/image_viewporter.rs) shows the
  viewporter half. That is about 50 lines of glue.
- **wayrs** (what wlr-which-key uses): smaller, single-maintainer, last release
  2025-05 (wayrs-client 1.3.1). It works fine, but the event loop is a
  hand-written `poll` ([main.rs L145-165, L505-522](https://github.com/MaxVerevkin/wlr-which-key/blob/f557084a0cd0feaa5ac6038591ce331bd1b3bfce/src/main.rs#L145-L165)) and
  the ecosystem (examples, other users) is much smaller.

### Drawing + text

**A. pangocairo (Cairo + Pango), as wlr-which-key, mako and fnott-style C tools do**

- Pros: the most mature text on Linux. HarfBuzz shaping, **fontconfig matching,
  so user aliases, `fc-match` substitution and per-glyph fallback behave exactly
  like the rest of the desktop**, Pango markup (bold key, dim label) for free,
  `FontDescription` strings like `"JetBrains Mono Bold 11"` as the config value.
  Cairo has arcs, strokes and anti-aliasing built in. Fractional scale is just
  `ctx.scale(1.5)` on a buffer of `round(w*1.5) x round(h*1.5)`.
- Cons: links system C libraries through the gtk-rs `-sys` crates
  (`glib-sys`, `gobject-sys`, `gio-sys`, `pango-sys`, `pangocairo-sys`, plus
  cairo, harfbuzz, fontconfig and freetype underneath), found with pkg-config. On
  NixOS that means `pkg-config`, `cairo`, `pango`, `glib` must be in the dev
  shell and the Nix package's `buildInputs`. There is no `devenv.nix` yet, and
  `pkg-config` is not on PATH on this machine, so this stack does not build here
  as-is. `unsafe` is needed to wrap the shm mmap in a Cairo surface.
  Resolved tree (`cargo tree`, pangocairo 0.22 + SCTK without default features):
  91 crates.

**B. tiny-skia + cosmic-text (pure Rust)**

- tiny-skia 0.12.0: CPU rasteriser with anti-aliased `fill_path` /
  `stroke_path`. It has `from_rect`, `from_circle`, `push_oval` but **no
  rounded-rect helper**
  ([path_builder.rs](https://github.com/linebender/tiny-skia/blob/main/path/src/path_builder.rs)), so you write a
  four-cubic rounded rect yourself (about 15 lines). Pixel format is premultiplied
  RGBA, while `wl_shm` ARGB8888 is BGRA in memory on little-endian, so you either
  swizzle after drawing or request `Abgr8888` if the compositor offers it.
- cosmic-text 0.19.0: shaping (`harfrust`), layout, bidi, fallback, rasterisation
  through `swash`, fonts through `fontdb`
  ([Cargo.toml](https://github.com/pop-os/cosmic-text/blob/b07cb90a872cb9fec7fea1c72d734f81907fe3ad/Cargo.toml)). Default features include `fontconfig`, which
  makes fontdb parse fontconfig's XML config (`/etc/fonts/fonts.conf`, user
  config) to find font dirs and the generic aliases
  ([fontdb lib.rs L505-575](https://github.com/RazrFalcon/fontdb/blob/ecb707e6096b59146b750f66a32c125a43515192/src/lib.rs#L505-L575)). It does not call
  libfontconfig.
- Pros: no C dependencies beyond what `wayland-client` needs, static binary,
  trivial Nix packaging, no `unsafe` for drawing. 84 crates (same SCTK base).
- Cons, found in the source and confirmed by the benchmark below:
  1. **No fontconfig matching.** fontdb only reads config files; it does no
     `fc-match`-style substitution. If the configured family is not installed,
     cosmic-text falls back to its own choice. In the benchmark the missing family
     "JetBrains Mono" rendered in a **proportional** sans, while `fc-match` would
     have picked the user's monospace font (GeistMono Nerd Font Mono).
  2. **Generic families are overridden.** fontdb applies fontconfig's
     `monospace` / `sans-serif` aliases
     ([lib.rs L537-555](https://github.com/RazrFalcon/fontdb/blob/ecb707e6096b59146b750f66a32c125a43515192/src/lib.rs#L537-L555)), but cosmic-text then
     hard-codes `set_monospace_family("Noto Sans Mono")` and
     `set_sans_serif_family("Open Sans")` with a `//TODO: configurable default fonts`
     ([system.rs L280-285](https://github.com/pop-os/cosmic-text/blob/b07cb90a872cb9fec7fea1c72d734f81907fe3ad/src/font/system.rs#L280-L285)). So
     `font = "monospace"` does not follow the user's fontconfig setting unless
     wm-which-key builds the `fontdb::Database` itself and calls
     `FontSystem::new_with_locale_and_db`.
  3. No markup language; bold/colour spans go through `AttrsList` by hand.
  4. Glyph drawing is a per-pixel callback (`Buffer::draw`), so blending into the
     Pixmap is your code.

**C. Bigger frameworks** (`iced_layershell` / `layershellev` 0.19.1, GTK4 +
gtk4-layer-shell): they bring a GPU or GTK stack, many more dependencies and
slower startup to draw one static panel. Not a good fit.

## 4. HiDPI and fractional scaling

The right approach is the same for every drawing stack, and it lives in the
Wayland layer, not the renderer:

1. Bind `wp_fractional_scale_manager_v1` and `wp_viewporter` (both offered by
   Hyprland and Umbriel, section 1).
2. `preferred_scale` arrives as a numerator over 120
   ([fractional-scale-v1.xml L92-99](https://gitlab.freedesktop.org/wayland/wayland-protocols/-/blob/309f384d8811c424cee01fd91612c0c1b176ae36/staging/fractional-scale/fractional-scale-v1.xml#L92-L99)).
3. Render into a buffer of `round(w * s) x round(h * s)`, keep `wl_surface`
   buffer scale at 1, and set the viewport destination to the logical size
   ([L30-45](https://gitlab.freedesktop.org/wayland/wayland-protocols/-/blob/309f384d8811c424cee01fd91612c0c1b176ae36/staging/fractional-scale/fractional-scale-v1.xml#L25-L45)).
4. Fallback when the globals are missing: integer `preferred_buffer_scale`
   (wl_surface v6), the way wlr-which-key does.

With Cairo you apply `s` as a transform. With tiny-skia/cosmic-text you multiply
the font size, line height, padding, radius and border width by `s` (the
benchmark does this). Pango lays text out against hinted metrics by default, so
widths can shift slightly between scales; turning off metric hinting
(`cairo::FontOptions::set_hint_metrics(Off)` through
`pangocairo::functions::context_set_font_options`) avoids that. That last
point comes from Cairo/Pango API knowledge, not something checked here.

## 5. Startup and show latency (measured)

Scratch benchmark (not committed): cosmic-text 0.19.0 + tiny-skia 0.12.0,
release build, this machine (805 faces indexed, warm page cache). It renders a
420x300 logical Popup at scale 1.5 (630x450 px) with 15 Hint lines, rounded
rect, fill and border. Five runs:

| Step | Time |
|---|---|
| `FontSystem::new()` (fontdb system scan) | 7.7-9.5 ms |
| shape 15 lines | 6.2-7.9 ms (first shaping, cold glyph caches) |
| fill + stroke + raster glyphs | 13.5-14.4 ms (naive per-pixel `fill_rect` blending) |
| total | 27-32 ms |

cosmic-text documents that `FontSystem::new` "can take up to a second" in
release builds ([system.rs L186-190](https://github.com/pop-os/cosmic-text/blob/b07cb90a872cb9fec7fea1c72d734f81907fe3ad/src/font/system.rs#L186-L190)). That is
a worst case for large font sets or a cold disk. git HEAD has a
`FontSystem::new_cached` on-disk index, but it is **not in the 0.19.0 release**
(`src/font/cache.rs` is missing at tag `0.19.0`).

Pango was not benchmarked because its system libraries are not available here
without a dev shell. Pango goes through libfontconfig, which reads the
prebuilt `fc-cache` (`fc-match` took 7 ms wall time on this machine), so its
first-frame cost should be in the same range, but this is not measured.

**For wm-which-key this matters little**: it is a long-lived daemon. Font loading
happens once at startup, and each Popup show only reshapes a few dozen short
lines, which is well under the ~300 ms default show delay with either stack. It
pays to keep the layer surface and font state alive between shows, or at least
the font state, and to create the layer surface when the Submap is entered.

## 6. Trade-off summary

| | SCTK + pangocairo | SCTK + tiny-skia + cosmic-text | wayrs + pangocairo (wlr-which-key) |
|---|---|---|---|
| Font family/size config | Pango description string, fontconfig matching | family name + px size; no fc-match substitution; generic families need manual DB setup | as first column |
| Text quality / fallback | best (HarfBuzz + fontconfig fallback) | good shaping (harfrust) and swash raster; fallback is cosmic-text's own | best |
| Rounded corners / border | `arc` + `stroke` built in | hand-built cubic path, then `fill_path`/`stroke_path` | built in |
| System deps (NixOS) | cairo, pango, glib, harfbuzz, fontconfig, freetype + pkg-config | none beyond wayland | as first column |
| Crates (resolved) | 91 | 84 | not measured |
| Fractional scale | manual protocol glue + `ctx.scale` | manual protocol glue + scale all metrics | integer only today |
| unsafe | wrapping shm in an ImageSurface | none needed | same as first column |
| Event loop for IPC + timer | calloop | calloop | hand-written `poll` |

## Answer

**Recommendation: SCTK 0.21 (layer shell, outputs, shm SlotPool, calloop) for
Wayland, and pangocairo 0.22 (Cairo + Pango) for drawing.** Add your own small
`wp_fractional_scale_v1` + `wp_viewporter` glue, falling back to integer
`preferred_buffer_scale`.

- **What wlr-which-key does:** it is *not* SCTK nor tiny-skia/cosmic-text. It uses
  `wayrs-client`/`wayrs-utils` + `pangocairo`, draws rounded corners with Cairo
  arcs, renders text with Pango layouts from a `FontDescription` string, and
  supports integer scale only (no fractional-scale/viewporter).
- **Why Pango over cosmic-text here:** the ticket's key requirement is good text with
  a *configurable font family*. Pango resolves families through fontconfig exactly
  like the rest of the desktop, so aliases, substitution and fallback work.
  cosmic-text 0.19 does no fc-match substitution: a missing family fell back to a
  proportional font in testing, and it hard-codes the `monospace`/`sans-serif`
  generics. The cost is C dependencies (cairo, pango, glib, harfbuzz, fontconfig,
  freetype + pkg-config), and on NixOS that is a `devenv.nix`/flake concern
  rather than a real problem.
- **Why SCTK over wayrs:** typed layer-shell API with an output argument, output
  tracking and calloop for the IPC socket and show-delay timer, all in the main
  ecosystem crate. wayrs works but is smaller and had no release since 2025-05.
- **Viable alternative:** SCTK + tiny-skia 0.12 + cosmic-text 0.19, if a
  pure-Rust, no-pkg-config build matters more than fontconfig-exact font
  matching. To make it acceptable, build the `fontdb::Database` yourself, set
  the generic families from fontconfig, and pick monospace fallback explicitly.
- **Latency** does not decide between them for a daemon. The pure-Rust path
  measured about 8 ms font indexing and about 30 ms for a first full frame. Pango
  should be similar but was not measured.

**Uncertain / not verified:**
- Pango/Cairo latency and fractional-scale text quality were not measured (no
  pkg-config/pango in this environment).
- Hyprland's and Umbriel's fractional-scale behaviour **on layer surfaces** comes
  from source reading, not a live test.
- Umbriel offers layer-shell v4, not v5. That does not matter for the features
  needed here.
- fontdb indexed 805 faces where `fc-list` prints 1592 lines. The gap is not
  explained (fc-list may count named instances or duplicates).
