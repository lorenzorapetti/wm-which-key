# Pangocairo or pure-Rust rendering for the Popup?

Type: grilling
Status: open
Label: wayfinder:grilling
Parent: [map](../map.md)

## Question

[Popup render stack](03-popup-render-stack.md) recommends SCTK + pangocairo (correct fontconfig font family resolution; needs C libraries and a devenv.nix or flake) over SCTK + tiny-skia + cosmic-text (pure Rust; weaker font fallback, hand-drawn shapes). Which one does v1 commit to, and does that bring in a devenv.nix?
