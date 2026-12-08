# How does wm-which-key learn a Hint's target Submap and label when the compositor doesn't say?

Type: grilling
Status: open
Label: wayfinder:grilling
Parent: [map](../map.md)
Blocked by: 04

## Question

Hyprland 0.57 `binds -j` can't say which Submap a submap bind enters or whether it exits ([Hyprland IPC](01-hyprland-ipc.md)). Umbriel has no bind listing, no descriptions and no reload event ([Umbriel IPC](02-umbriel-ipc.md)). Which source does wm-which-key use for each fact (a description naming convention, a Lua helper publishing `custom>>` events, parsing `umbriel config get keybinds` / action text, watching config files, wm-which-key's own override file, upstream feature requests), and what does it accept as degraded behaviour until upstream catches up?
