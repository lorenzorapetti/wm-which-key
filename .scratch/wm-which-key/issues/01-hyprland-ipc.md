# What do Hyprland's IPC event socket and hyprctl binds -j provide for wm-which-key: submap enter/leave events, config-reload events, focused monitor, per-bind submap membership, bindd descriptions, and binds whose dispatcher is submap <name> (to detect child Submaps and exit binds)?

Type: research
Status: resolved
Label: wayfinder:research
Parent: [map](../map.md)

Research: branch `research/hyprland-ipc`, file `research/hyprland-ipc.md` (worktree `../wm-which-key-research-hyprland-ipc`)

## Question

What do Hyprland's IPC event socket and `hyprctl binds -j` provide for wm-which-key: submap enter/leave events, config-reload events, focused monitor, per-bind submap membership, `bindd` descriptions, and binds whose dispatcher is `submap <name>` (to detect child Submaps and exit binds)? Is a crate such as `hyprland-rs` mature and current enough to use, or should we speak the socket protocol directly?

## Answer

Hyprland 0.57.2's IPC covers nearly everything: `submap>>NAME` (empty name = back to default; it also fires when the same Submap is entered again), `configreloaded>>`, `focusedmon`/`focusedmonv2`, and `binds -j` with `submap`, `description`, `has_description`. **Gap:** since 0.57's switch to a Lua-only config, a submap bind's `arg` is a Lua reference number, so `binds -j` can't say which Submap a bind enters (or whether it exits). **hyprland-rs: don't use it** (inactive, beta, GPL-3, no Lua support, missing fields); speak the sockets directly (~150–250 LOC). Unverified: whether a reload resets the active Submap. Detail: branch `research/hyprland-ipc`, `research/hyprland-ipc.md`.
