# Hyprland IPC for wm-which-key

Research ticket: what Hyprland's event socket and `hyprctl binds -j` give wm-which-key (Submap enter/leave, config reload, focused monitor, per-bind Submap membership, bind descriptions, binds that switch Submap), and whether to use `hyprland-rs` or speak the socket protocol directly.

## Sources and versions

- Hyprland source at tag **v0.57.2** (the latest release, dated 2026-11-09). Links below point to that tag. `main` at `d3e41f9` (2026-12-08) has the same code at slightly different line numbers.
- Hyprland wiki at `ad3bb01` (2026-12-08): [IPC page](https://wiki.hypr.land/IPC/) (`content/ipc/_index.md`) and [Submaps page](https://wiki.hypr.land/Configuring/Basics/Binds/) (`content/configuring/core/binds/submaps.md`).
- Older tags (v0.54.0, v0.56.0), to compare with the hyprlang-config era.
- `hyprland-rs` git `master` at `c7037d4` (2026-07-25), plus the [crates.io API](https://crates.io/api/v1/crates/hyprland) and its GitHub issues.
- A live check against the running Hyprland 0.57.2 (commit `11cbc6c`), using `hyprctl binds -j`, `hyprctl monitors -j` and a Lua config that has submaps.

## Context that changes the question: Hyprland is Lua-only since 0.57

- Hyprland 0.55 and 0.56 shipped two config managers side by side: `CONFIG_LEGACY` (hyprlang, `hyprland.conf`) and `CONFIG_LUA` (`src/config/ConfigManager.hpp` at [v0.56.0](https://github.com/hyprwm/Hyprland/blob/v0.56.0/src/config/ConfigManager.hpp#L27-L30)).
- [hyprwm/Hyprland#15539](https://github.com/hyprwm/Hyprland/pull/15539), "config: remove legacy config support", was merged on 2026-07-22. In v0.57.x the enum has only `CONFIG_LUA` ([ConfigManager.hpp#L27-L29](https://github.com/hyprwm/Hyprland/blob/v0.57.2/src/config/ConfigManager.hpp#L27-L29)), and `src/config/legacy/` is gone.
- Lua config defines binds like this:
  - `hl.bind(keys, dispatcher_or_function, opts)`
  - Submaps: `hl.define_submap(name, [reset,] fn)`
  - Switching Submap: `hl.dsp.submap("name")` / `hl.dsp.submap("reset")`

  See the [Submaps wiki page](https://wiki.hypr.land/Configuring/Basics/Binds/).
- `hyprctl dispatch` now evaluates `hl.dispatch(<arg>)` as Lua ([Commands.cpp#L1332-L1347](https://github.com/hyprwm/Hyprland/blob/v0.57.2/src/ipc/s1/Commands.cpp#L1332-L1347)). The old `dispatch submap foo` syntax no longer works.

Everything below is about **0.57.x (Lua)** unless marked otherwise.

## 1. Event socket (socket2)

- **Path:** `$XDG_RUNTIME_DIR/hypr/$HYPRLAND_INSTANCE_SIGNATURE/.socket2.sock` ([wiki IPC](https://wiki.hypr.land/IPC/), [s2/Unix.cpp#L93](https://github.com/hyprwm/Hyprland/blob/v0.57.2/src/ipc/s2/Unix.cpp#L93)).
- **Wire format:** one line per event, `EVENT>>DATA\n`. Data is cut to 1024 bytes ([s2/S2.cpp#L20](https://github.com/hyprwm/Hyprland/blob/v0.57.2/src/ipc/s2/S2.cpp#L20)).
- **Protocol:** write-only from the compositor. No handshake and no subscription filter; the client reads lines and ignores the ones it doesn't need.

### Submap enter/leave: `submap>>NAME`

- One event, `submap`, covers both directions. Its data is the new Submap's name, or **empty** when returning to the default (global) binds. There is no separate "leave" event: going from Submap A to Submap B is a single `submap>>B`. Wiki: "emitted when a keybind submap changes. Empty means default."
- The only emitter is `Actions::setSubmap` ([ConfigActions.cpp#L1741-L1756](https://github.com/hyprwm/Hyprland/blob/v0.57.2/src/config/shared/actions/ConfigActions.cpp#L1741-L1756)):
  - `"reset"` and `""` emit `submap>>`.
  - A registered name emits `submap>>name`.
  - An unknown name returns an error and emits nothing.
  - It does **not** check whether the Submap actually changed, so re-entering the current Submap emits the event again. The daemon must be idempotent.
- The automatic return set by `hl.define_submap(name, reset, fn)` also goes through `setSubmap` ([keybinds/Manager.cpp#L641-L643](https://github.com/hyprwm/Hyprland/blob/v0.57.2/src/keybinds/Manager.cpp#L641-L643)), so it emits the event too.
- **Current-state query** (for startup or reconnect): `hyprctl submap` / `j/submap` returns the current name, or the literal `"default"` when none is active ([Commands.cpp#L2054-L2060](https://github.com/hyprwm/Hyprland/blob/v0.57.2/src/ipc/s1/Commands.cpp#L2054-L2060)). Note the mismatch: the event uses `""` for the default, the query uses `"default"`.
- The same behaviour, with the same event name and data, already existed in the hyprlang era ([v0.54.0 KeybindManager.cpp#L2221-L2241](https://github.com/hyprwm/Hyprland/blob/v0.54.0/src/managers/KeybindManager.cpp#L2221-L2241)).

### Config reload: `configreloaded>>`

- Emitted with empty data at the end of a Lua config (re)load, after `m_events.config.reloaded`. It is skipped in `--verify-config` mode ([lua/ConfigManager.cpp#L824-L826](https://github.com/hyprwm/Hyprland/blob/v0.57.2/src/config/lua/ConfigManager.cpp#L824-L826)).
- A reload rebuilds the bind registry, so this is the cue to re-run `binds -j`.
- *Uncertain:* I did not trace whether a reload resets the active Submap or emits a `submap` event. The daemon should re-query `submap` after `configreloaded`.

### Focused monitor: `focusedmon` / `focusedmonv2`

- `focusedmon>>MONNAME,WORKSPACENAME` and `focusedmonv2>>MONNAME,WORKSPACEID` ([FocusState.cpp#L286-L287](https://github.com/hyprwm/Hyprland/blob/v0.57.2/src/desktop/state/FocusState.cpp#L286-L287); the wiki labels both "MONNAME,WORKSPACEADDRESS").
- They fire when the active monitor changes, including on mouse movement (wiki note on `workspace`).
- Initial state: `hyprctl monitors -j` gives each monitor a `"focused": bool` and a `"name"` ([Commands.cpp#L250](https://github.com/hyprwm/Hyprland/blob/v0.57.2/src/ipc/s1/Commands.cpp#L250); live check on 0.57.2: `[["DP-1", true]]`).
- The monitor name (connector, e.g. `DP-1`) is what to match against `wl_output.name` when placing the layer surface. `monitoradded`/`monitorremoved` (and their `v2` forms) cover hotplug.

### Other events worth knowing

- `custom>>DATA` is emitted by the `hl.dsp.event("...")` dispatcher ([ConfigActions.cpp#L1321](https://github.com/hyprwm/Hyprland/blob/v0.57.2/src/config/shared/actions/ConfigActions.cpp#L1321), [LuaBindingsDispatchers.cpp#L352-L360](https://github.com/hyprwm/Hyprland/blob/v0.57.2/src/config/lua/bindings/LuaBindingsDispatchers.cpp#L352-L360)). A user config can use it to push arbitrary metadata to the daemon (see "Workarounds").
- Inside the config, Lua can subscribe to `keybinds.submap` ([LuaEventHandler.cpp#L148](https://github.com/hyprwm/Hyprland/blob/v0.57.2/src/config/lua/LuaEventHandler.cpp#L148)). This is not IPC, but a config-side helper could use it.

## 2. `hyprctl binds -j` (socket1 request `j/binds`)

- Socket1 is `.socket.sock`: one request per connection, written as `[flags]/command`.
- Hyprland handles socket1 synchronously, so clients must open the socket, send the request, read the reply and close immediately ([wiki IPC](https://wiki.hypr.land/IPC/)).

### JSON shape

From [Commands.cpp#L1199-L1256](https://github.com/hyprwm/Hyprland/blob/v0.57.2/src/ipc/s1/Commands.cpp#L1199-L1256):

```json
{ "locked": false, "mouse": false, "release": false, "repeat": false, "longPress": false,
  "non_consuming": false, "auto_consuming": false, "has_description": true,
  "modmask": 64, "submap": "resize", "submap_universal": "false",
  "key": "ESCAPE", "keycode": 0, "catch_all": false, "description": "Exit Submap",
  "allow_input_capture": false, "dispatcher": "HL.Dispatcher(submap)", "arg": "142" }
```

The JSON is built by hand with `std::format`, not by a serializer. Quirks:

- `submap_universal` is a **quoted string** (`"true"`/`"false"`), not a bool.
- Strings go through `escapeJSONStrings`.

### Per-bind Submap membership

**Yes.**

- `"submap"` is the name of the Submap the bind was defined in, and `""` for global binds. It is taken from `hl.define_submap` nesting when the config is parsed ([LuaBindingsToplevel.cpp#L96](https://github.com/hyprwm/Hyprland/blob/v0.57.2/src/config/lua/bindings/LuaBindingsToplevel.cpp#L96)).
- `"submap_universal"` marks binds that are active in every Submap. The Popup should list them in each Submap, or at least know about them.
- Hyprland has no "list Submaps" request. The set of Submaps is the set of distinct `submap` values.

### Descriptions (`bindd` equivalent)

**Yes.**

- `"description"` and `"has_description"`.
- In Lua the description comes from `opts.description` (or `opts.desc`) ([LuaBindingsToplevel.cpp#L154-L158](https://github.com/hyprwm/Hyprland/blob/v0.57.2/src/config/lua/bindings/LuaBindingsToplevel.cpp#L154-L158)).
- Under hyprlang (≤0.56) it came from the `d` bind flag (`bindd`).

### Key

- `"modmask"` is a bitmask of the xkb modifiers (SHIFT=1, CAPS=2, CTRL=4, ALT=8, MOD2=16, MOD3=32, SUPER=64, MOD5=128).
- `"key"` is the key name.
- `"keycode"` is non-zero for `code:NN` binds, and `key` is then empty ([Commands.cpp#L1229-L1233](https://github.com/hyprwm/Hyprland/blob/v0.57.2/src/ipc/s1/Commands.cpp#L1229-L1233)).
- `"catch_all"` marks `catchall` binds.

### Dispatcher and target Submap: the main gap under Lua

`binds -j` **does not reveal which Submap a `hl.dsp.submap(...)` bind switches to**, so the daemon cannot tell a child-Submap bind from an exit bind:

- `"dispatcher"` is `luaL_tolstring()` of the bind's second argument ([LuaBindingsToplevel.cpp#L76](https://github.com/hyprwm/Hyprland/blob/v0.57.2/src/config/lua/bindings/LuaBindingsToplevel.cpp#L76), [#L94](https://github.com/hyprwm/Hyprland/blob/v0.57.2/src/config/lua/bindings/LuaBindingsToplevel.cpp#L94)):
  - For a built-in dispatcher object it is `HL.Dispatcher(<name>)` ([LuaBindingsDispatcherUtils.cpp#L33-L42](https://github.com/hyprwm/Hyprland/blob/v0.57.2/src/config/lua/bindings/LuaBindingsDispatcherUtils.cpp#L33-L42)), e.g. `HL.Dispatcher(submap)`.
  - For a Lua function it is `function: 0x…`, a pointer that tells you nothing.
- `"arg"` is `std::to_string(LUA_REF->id())`, a Lua registry reference number ([LuaBindingsToplevel.cpp#L95](https://github.com/hyprwm/Hyprland/blob/v0.57.2/src/config/lua/bindings/LuaBindingsToplevel.cpp#L95)). It is **not** the dispatcher's argument.
- The target name of `hl.dsp.submap("resize")` only exists as a C-closure upvalue ([LuaBindingsDispatchers.cpp#L306-L314](https://github.com/hyprwm/Hyprland/blob/v0.57.2/src/config/lua/bindings/LuaBindingsDispatchers.cpp#L306-L314)). Nothing exposes it, neither IPC nor the Lua keybind object (whose `handler`/`arg` fields return the same strings, [LuaKeybind.cpp](https://github.com/hyprwm/Hyprland/blob/v0.57.2/src/config/lua/objects/LuaKeybind.cpp)).
- The auto-return target from `hl.define_submap(name, reset, fn)` is stored as `metadata.submapReset` but is not printed by `binds -j`.
- Binds written as Lua functions that call `hl.dispatch(hl.dsp.submap("reset"))` (as the wiki's "resize and close" example does) are opaque `function: 0x…` binds.

Live check on 0.57.2: the user's config has 117 binds in Submaps `""`, `resize` and `layout`. The Submap-switching binds all look like `dispatcher: "HL.Dispatcher(submap)", arg: "103"` (enter resize), `"142"` (Escape → reset), `"215"` (enter layout). The only things that tell them apart are the user-written descriptions ("Resize Submap", "Exit Submap"). 30+ binds show as `function: 0x…`.

What *can* be inferred:

- `dispatcher == "HL.Dispatcher(submap)"` means "this bind changes Submap".
- A bind like that **inside** Submap X is usually an exit or a sideways jump.
- The same kind of bind **outside** a Submap, in the global map, enters *some* Submap, but which one is unknown.

**Hyprlang era (≤0.56, legacy config):** `dispatcher` and `arg` were the raw strings (`"submap"`, `"resize"` / `"reset"`) ([v0.54.0 HyprCtl.cpp](https://github.com/hyprwm/Hyprland/blob/v0.54.0/src/debug/HyprCtl.cpp), `kb->handler`, `kb->arg`). So child-Submap and exit detection worked there. That path is gone in 0.57.

### Workarounds for child-Submap and exit detection (0.57+)

1. **Observe at runtime:** record `(Submap before, bind pressed?) → submap>>after`. This is impossible in practice: the daemon never sees keys, so it can't link a transition to a bind.
2. **Naming or description convention:** for example, the description is the target Submap's name, or binds tagged by the user. This is fragile but needs no config changes beyond descriptions.
3. **Config-side helper (recommended to evaluate):** ship a small Lua module that the user `require`s. It wraps `hl.dsp.submap` / `hl.define_submap`, records `(submap, key) → target`, and publishes that, for example:
   - at load time via `hl.dsp.event(...)` → `custom>>…` on socket2, or
   - by writing a JSON file.

   This needs an opt-in from the user's config.
4. Ask upstream to expose the Submap target, or `submapReset`, in `binds -j`. *Not checked:* whether an issue for this already exists.

## 3. `hyprland-rs`: use it or not?

### Releases

- crates.io: latest is **0.4.0-beta.3**, published **2025-09-24**. `max_stable_version` is **0.3.13** ([crates.io API](https://crates.io/api/v1/crates/hyprland)).
- Edition 2021 on crates.io, GPL-3.0-or-later, default features pull in tokio.
- Nothing has been published in the ~14 months since then, which include Hyprland 0.55 → 0.57.

### Git master (`c7037d4`, 2026-07-25)

- Some 0.55 field updates were merged (structs for clients, workspaces and layers, plus the version struct).
- No Lua support.
- Issue [#391](https://github.com/hyprland-community/hyprland-rs/issues/391), "dispatches do not work on hyprland 0.55", is open. The maintainer writes there that they no longer use Hyprland. The Lua PR #389 is unmerged and opt-in.
- Issue [#402](https://github.com/hyprland-community/hyprland-rs/issues/402), "Status on maintenance and usability", is open. The maintainer says nobody has tested the betas.
- Note that the claims about publishing in these issue threads come from commenters. I verified only the release dates and the code.

### Coverage of what wm-which-key needs

- **Events:** `Event::SubMapChanged(String)`, `Event::ConfigReloaded`, and `ActiveMonitorChanged` (from `focusedmon`) are all parsed ([event_listener/shared.rs#L600-L624](https://github.com/hyprland-community/hyprland-rs/blob/c7037d4ce5c64e7f376a58802b806471792b0993/src/event_listener/shared.rs#L600-L624), [#L709-L733](https://github.com/hyprland-community/hyprland-rs/blob/c7037d4ce5c64e7f376a58802b806471792b0993/src/event_listener/shared.rs#L709-L733)). That part still works, because the socket2 format has not changed.
- **`Bind` struct** ([data/regular.rs#L560-L585](https://github.com/hyprland-community/hyprland-rs/blob/c7037d4ce5c64e7f376a58802b806471792b0993/src/data/regular.rs#L560-L585)):
  - It has `locked, mouse, release, repeat, modmask: u16, submap, key, keycode: i16, dispatcher, arg, description`.
  - It lacks `submap_universal`, `catch_all`, `has_description`, `non_consuming` and `longPress`.
  - `keycode: i16` is narrower than Hyprland's `uint32`.
  - It still deserializes today, because serde ignores unknown fields.
- **Dispatch:** the dispatch module emits hyprlang syntax, which is broken on Lua-only 0.57. wm-which-key does not need it.

### Verdict

**Speak the protocol directly.** What we need is small:

- a line reader on `.socket2.sock` that splits on the first `>>`;
- 3 one-shot socket1 requests: `j/binds`, `j/monitors`, `submap`;
- serde structs for the few fields we use, which adds `submap_universal` (a string) and `catch_all`.

That is roughly 150–250 lines. It avoids:

- a GPL-3.0 dependency;
- an unmaintained beta crate pinned to a pre-Lua world;
- forcing a tokio runtime onto the daemon.

`hyprland-rs` is a useful reference for socket path resolution (`HYPRLAND_INSTANCE_SIGNATURE`, `XDG_RUNTIME_DIR`, instance selection).

## Answer

- **Submap enter/leave:** one socket2 event, `submap>>NAME`, with an empty NAME meaning back to the default map. It fires on every `setSubmap`, including repeats and `define_submap` auto-reset. Initial state comes from `hyprctl submap`, which returns `"default"` for none.
- **Config reload:** `configreloaded>>` (empty data), emitted after the Lua config finishes (re)loading. Use it to re-fetch `j/binds`.
- **Focused monitor:** `focusedmon>>MON,WSNAME` / `focusedmonv2>>MON,WSID` on change. Initial state from `j/monitors` `"focused"`. Hotplug via `monitoradded`/`monitorremoved` (and `v2`).
- **Per-bind Submap membership:** yes. `binds -j` has `"submap"` (`""` = global) and `"submap_universal"` (a string `"true"`/`"false"`). Hyprland has no Submap list request; derive it from the binds.
- **Descriptions:** yes. `"description"` and `"has_description"` come from Lua `opts.description` (formerly `bindd`).
- **Binds whose dispatcher is `submap <name>`:** **not available on Hyprland ≥0.57.**
  - Config is Lua-only since PR #15539, and `binds -j` reports `dispatcher: "HL.Dispatcher(submap)"` with `arg` set to an opaque Lua registry ref. Function binds show only `function: 0x…`.
  - We can tell that a bind switches Submap, but not where to. So child Submaps cannot be told apart from exit binds, and Submap trees cannot be reconstructed from IPC alone.
  - It worked on ≤0.56 hyprlang configs, where `arg` was the Submap name.
  - Options: a description convention, a config-side Lua helper that publishes the map (for example via `hl.dsp.event` → `custom>>`), or an upstream request.
- **hyprland-rs:** do not depend on it.
  - Last release 0.4.0-beta.3 (2025-09-24); maintainer inactive; no Lua support; dispatch broken on 0.55+; `Bind` struct is missing fields.
  - Its event parsing would still work, but the protocol is small enough to implement directly, and doing so avoids GPL-3.0 and tokio.

**Uncertain or not verified:**

- Whether a config reload resets the active Submap or emits `submap`.
- Whether an upstream issue already asks to expose the Submap target in `binds -j`.
- `focusedmon` data: the wiki says WORKSPACEADDRESS, the code sends the workspace name (v1) or the id (v2).
- Everything is checked against v0.57.2 and `main` as of 2026-12-08. The Lua API is new and may change.
