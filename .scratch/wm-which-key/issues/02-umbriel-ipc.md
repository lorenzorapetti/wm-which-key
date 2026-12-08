# Does Umbriel (https://github.com/noctalia-dev/umbriel, docs https://docs.noctalia.dev/umbriel/) have Submaps or an equivalent (modes, key chords)?

Type: research
Status: resolved
Label: wayfinder:research
Parent: [map](../map.md)

Research: branch `research/umbriel-ipc`, file `research/umbriel-ipc.md` (worktree `../wm-which-key-research-umbriel-ipc`)

## Question

Does Umbriel (https://github.com/noctalia-dev/umbriel, docs https://docs.noctalia.dev/umbriel/) have Submaps or an equivalent (modes, key chords)? Does it expose an IPC socket with an event stream (Submap enter/leave, config reload, focused output) and a way to list binds with descriptions? Is there a Rust crate or documented protocol? If something is missing, is it on their roadmap or easy to request upstream?

## Answer

Umbriel has Hyprland-style Submaps (`submap <name>` / `submap reset`) that **nest as a stack** (`reset` pops one level). It has a documented JSON-lines IPC socket with a `submap` event (name, or null) and the focused output (`outputs`/`workspaces` events). **Gaps:** no config-reload event, no bind-listing query, no per-bind descriptions (`umbriel config get keybinds` returns the raw table; labels could come from action text plus Umbriel's built-in action descriptions). No usable Rust crate; write our own client. Upstream: #799 (bind descriptions) and #246 (Submap overlay) are open with no reply; IPC additions are in scope for the project (Discord first). Unverified against a live session. Detail: branch `research/umbriel-ipc`, `research/umbriel-ipc.md`.
