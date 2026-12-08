# What do Hyprland's IPC event socket and hyprctl binds -j provide for wm-which-key: submap enter/leave events, config-reload events, focused monitor, per-bind submap membership, bindd descriptions, and binds whose dispatcher is submap <name> (to detect child Submaps and exit binds)?

Type: research
Status: open
Label: wayfinder:research
Parent: [map](../map.md)

## Question

What do Hyprland's IPC event socket and `hyprctl binds -j` provide for wm-which-key: submap enter/leave events, config-reload events, focused monitor, per-bind submap membership, `bindd` descriptions, and binds whose dispatcher is `submap <name>` (to detect child Submaps and exit binds)? Is a crate such as `hyprland-rs` mature and current enough to use, or should we speak the socket protocol directly?
