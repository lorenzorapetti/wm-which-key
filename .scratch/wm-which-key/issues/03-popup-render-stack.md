# Which Rust stack should draw a non-focusable layer-shell Popup (keyboard interactivity none, anchor + margins, chosen output) with rounded corners, borders, padding and good text rendering with configurable font family/size?

Type: research
Status: resolved
Label: wayfinder:research
Parent: [map](../map.md)

Research: branch `research/popup-render-stack`, file `research/popup-render-stack.md` (worktree `../wm-which-key-research-popup-render-stack`)

## Question

Which Rust stack should draw a non-focusable layer-shell Popup (keyboard interactivity none, anchor + margins, chosen output) with rounded corners, borders, padding and good text rendering with configurable font family/size? How does wlr-which-key do it (smithay-client-toolkit? cairo/pango? tiny-skia + cosmic-text?), and what are the trade-offs on dependencies, HiDPI/fractional scaling and startup latency?

## Answer

Recommendation: **SCTK 0.21 + pangocairo 0.22** (fontconfig-correct font family resolution, Cairo for rounded corners and borders), plus ~50 LOC for fractional scaling and calloop for the IPC socket and delay timer. wlr-which-key uses wayrs + pangocairo with integer scaling only. A layer surface without keyboard focus is the default; the output is fixed at creation, so moving to another output means recreating the surface. Pure-Rust alternative: SCTK + tiny-skia + cosmic-text (no C libraries, but worse font fallback and hand-drawn shapes). Pango needs C libraries plus pkg-config → a devenv.nix or flake. Pango is unbenchmarked here. Detail: branch `research/popup-render-stack`, `research/popup-render-stack.md`.
