//! The Hyprland backend: speaks Hyprland's IPC sockets directly.

use std::ffi::OsString;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::thread::{self, JoinHandle};

use calloop::channel::Sender;
use serde::Deserialize;

use super::{BackendEvent, Bind, Kind, Modifier};

/// The paths of one Hyprland instance's sockets.
#[derive(Debug, Clone)]
pub struct Sockets {
    events: PathBuf,
    requests: PathBuf,
}

/// An environment variable the backend needs is unset.
#[derive(Debug)]
pub struct MissingEnv {
    pub var: &'static str,
}

impl Sockets {
    /// Resolves the sockets from the process environment.
    pub fn from_env() -> Result<Self, MissingEnv> {
        Self::from_env_vars(|name| std::env::var_os(name))
    }

    /// Resolves the sockets from `XDG_RUNTIME_DIR` and
    /// `HYPRLAND_INSTANCE_SIGNATURE`, as read by `var`.
    pub fn from_env_vars(var: impl Fn(&str) -> Option<OsString>) -> Result<Self, MissingEnv> {
        let runtime_dir = var("XDG_RUNTIME_DIR").ok_or(MissingEnv {
            var: "XDG_RUNTIME_DIR",
        })?;
        let signature = var("HYPRLAND_INSTANCE_SIGNATURE").ok_or(MissingEnv {
            var: "HYPRLAND_INSTANCE_SIGNATURE",
        })?;
        let instance = PathBuf::from(runtime_dir).join("hypr").join(signature);
        Ok(Self {
            events: instance.join(".socket2.sock"),
            requests: instance.join(".socket.sock"),
        })
    }

    /// Sends one request on its own connection and returns the reply.
    fn request(&self, request: &str) -> io::Result<String> {
        let mut stream = UnixStream::connect(&self.requests)?;
        stream.write_all(request.as_bytes())?;
        let mut reply = String::new();
        stream.read_to_string(&mut reply)?;
        Ok(reply)
    }

    /// The current Submap stack: Hyprland's stack holds 0 or 1 entries, and
    /// the `submap` request answers the literal `default` for none.
    fn current_stack(&self) -> io::Result<Vec<String>> {
        Ok(stack_of(match self.request("submap")?.trim() {
            "default" => "",
            name => name,
        }))
    }

    /// The connector name of the focused monitor, from `j/monitors`, or
    /// None when no monitor has focus.
    fn focused_output(&self) -> io::Result<Option<String>> {
        let reply = self.request("j/monitors")?;
        let monitors: Vec<HyprMonitor> = serde_json::from_str(&reply)?;
        Ok(monitors
            .into_iter()
            .find(|monitor| monitor.focused)
            .map(|monitor| monitor.name))
    }

    /// Every effective Bind, from `j/binds`.
    fn binds(&self) -> io::Result<Vec<Bind>> {
        let reply = self.request("j/binds")?;
        let binds: Vec<HyprBind> = serde_json::from_str(&reply)?;
        Ok(effective_binds(binds))
    }
}

/// One entry of `j/monitors`, keeping only the fields the backend reads.
#[derive(Deserialize)]
struct HyprMonitor {
    /// The connector name, as `wl_output.name` gives it.
    name: String,
    focused: bool,
}

/// One entry of `j/binds`, keeping only the fields the backend reads.
#[derive(Deserialize)]
struct HyprBind {
    submap: String,
    /// Hyprland writes this one as the string `"true"` or `"false"`.
    #[serde(deserialize_with = "bool_from_string")]
    submap_universal: bool,
    modmask: u32,
    key: String,
    /// Non-zero for `code:NN` Binds, whose `key` is then empty.
    keycode: u32,
    has_description: bool,
    description: String,
    dispatcher: String,
}

fn bool_from_string<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<bool, D::Error> {
    match String::deserialize(deserializer)?.as_str() {
        "true" => Ok(true),
        "false" => Ok(false),
        other => Err(serde::de::Error::invalid_value(
            serde::de::Unexpected::Str(other),
            &"\"true\" or \"false\"",
        )),
    }
}

/// The xkb modifier bits of `modmask`, in keycap order.
const MODIFIER_BITS: [(u32, Modifier); 4] = [
    (64, Modifier::Super),
    (1, Modifier::Shift),
    (4, Modifier::Ctrl),
    (8, Modifier::Alt),
];

/// The dispatcher of a Bind that enters or leaves a Submap.
const SUBMAP_DISPATCHER: &str = "HL.Dispatcher(submap)";

/// What a Bind running `dispatcher` does while active in `submap`.
/// Hyprland does not report where a submap Bind leads, so one inside a
/// Submap is taken to leave it, and one in the default layer is an Action.
fn kind(submap: &str, dispatcher: &str) -> Kind {
    if !submap.is_empty() && dispatcher == SUBMAP_DISPATCHER {
        Kind::ExitsSubmap
    } else {
        Kind::Action
    }
}

impl From<HyprBind> for Bind {
    fn from(bind: HyprBind) -> Self {
        Bind {
            kind: kind(&bind.submap, &bind.dispatcher),
            submap: bind.submap,
            modifiers: MODIFIER_BITS
                .iter()
                .filter(|(bit, _)| bind.modmask & bit != 0)
                .map(|&(_, modifier)| modifier)
                .collect(),
            // Written the way the config spells a keycode Bind.
            key: if bind.key.is_empty() {
                format!("code:{}", bind.keycode)
            } else {
                bind.key
            },
            description: bind.has_description.then_some(bind.description),
            action: bind.dispatcher,
        }
    }
}

/// Folds universal Binds into every Submap: each one is replaced, where it
/// stands, by one copy for the default layer and one for each Submap.
/// Hyprland has no Submap list, so the Submaps are those the Binds name.
fn effective_binds(binds: Vec<HyprBind>) -> Vec<Bind> {
    let mut submaps = vec![String::new()];
    for bind in &binds {
        if !bind.submap_universal && !submaps.contains(&bind.submap) {
            submaps.push(bind.submap.clone());
        }
    }
    binds
        .into_iter()
        .flat_map(|bind| {
            let universal = bind.submap_universal;
            let bind = Bind::from(bind);
            if universal {
                submaps
                    .iter()
                    .map(|submap| Bind {
                        submap: submap.clone(),
                        kind: kind(submap, &bind.action),
                        ..bind.clone()
                    })
                    .collect()
            } else {
                vec![bind]
            }
        })
        .collect()
}

/// The stack for a Submap name, where empty means the default layer.
fn stack_of(name: &str) -> Vec<String> {
    if name.is_empty() {
        Vec::new()
    } else {
        vec![name.to_owned()]
    }
}

/// Connects to the event socket and starts the backend thread. The thread
/// sends the current state, then every change, and ends when the event
/// socket closes, which drops `tx` and closes the channel.
pub fn spawn(sockets: Sockets, tx: Sender<BackendEvent>) -> io::Result<JoinHandle<()>> {
    // Connect before asking for the current state, so that no change made
    // in between is lost.
    let events = UnixStream::connect(&sockets.events)?;
    thread::Builder::new()
        .name("hyprland-backend".into())
        .spawn(move || forward_changes(&sockets, events, &tx))
}

fn forward_changes(sockets: &Sockets, events: UnixStream, tx: &Sender<BackendEvent>) {
    // A send fails only once the main loop has gone, so stop with it.
    let send = |event: BackendEvent| tx.send(event).is_ok();

    // Binds go first, so that the first Submap already has them. The last
    // Binds sent are kept, so that a reload sends only a real change.
    let mut binds = match sockets.binds() {
        Ok(binds) => {
            if !send(BackendEvent::BindsChanged(binds.clone())) {
                return;
            }
            Some(binds)
        }
        Err(e) => {
            eprintln!("wm-which-key: could not fetch the Hyprland binds: {e}");
            None
        }
    };

    // The output goes before the Submap, so that the first Popup is
    // already on it. With none, the compositor chooses.
    match sockets.focused_output() {
        Ok(Some(name)) => {
            if !send(BackendEvent::FocusedOutputChanged(name)) {
                return;
            }
        }
        Ok(None) => {}
        Err(e) => eprintln!("wm-which-key: could not query the focused Hyprland monitor: {e}"),
    }

    let mut stack = sockets.current_stack().unwrap_or_else(|e| {
        eprintln!("wm-which-key: could not query the current Hyprland submap: {e}");
        Vec::new()
    });
    if !send(BackendEvent::SubmapStackChanged(stack.clone())) {
        return;
    }

    let mut events = BufReader::new(events);
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        match events.read_until(b'\n', &mut bytes) {
            Ok(0) => return,
            Ok(_) => {}
            Err(e) => {
                eprintln!("wm-which-key: reading Hyprland events failed: {e}");
                return;
            }
        }
        // Event data such as window titles need not be UTF-8; a bad byte
        // must not end the stream.
        let line = String::from_utf8_lossy(&bytes);
        let line = line.strip_suffix('\n').unwrap_or(&line);
        let Some((event, data)) = line.split_once(">>") else {
            continue;
        };
        let sent = match event {
            "focusedmon" => {
                // `MON,WS`: connector names hold no comma, workspace names
                // may.
                let name = data.split_once(',').map_or(data, |(name, _)| name);
                send(BackendEvent::FocusedOutputChanged(name.to_owned()))
            }
            "submap" => {
                // Hyprland repeats the event when the active Submap is
                // entered again; only a real change is worth sending.
                let next = stack_of(data);
                if next == stack {
                    continue;
                }
                stack = next;
                send(BackendEvent::SubmapStackChanged(stack.clone()))
            }
            "configreloaded" => {
                // A reload can change every Bind. Binds go first, so that a
                // Submap the reload changes already has them.
                match sockets.binds() {
                    Ok(next) if binds.as_ref() != Some(&next) => {
                        binds = Some(next.clone());
                        if !send(BackendEvent::BindsChanged(next)) {
                            return;
                        }
                    }
                    Ok(_) => {}
                    Err(e) => {
                        eprintln!("wm-which-key: could not fetch the reloaded Hyprland binds: {e}")
                    }
                }
                // Whether a reload resets the active Submap is not known,
                // so ask rather than assume.
                match sockets.current_stack() {
                    Ok(next) if next != stack => {
                        stack = next;
                        send(BackendEvent::SubmapStackChanged(stack.clone()))
                    }
                    Ok(_) => true,
                    Err(e) => {
                        eprintln!(
                            "wm-which-key: could not query the reloaded Hyprland submap: {e}"
                        );
                        true
                    }
                }
            }
            _ => true,
        };
        if !sent {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use calloop::EventLoop;
    use calloop::channel::{self, Event};

    use super::*;
    use crate::backend::{Bind, Kind, Modifier};
    use crate::testing::{
        FakeHyprland, binds_json, hypr_bind, hypr_dispatcher_bind, hypr_monitor, monitors_json,
    };

    /// What the main loop has received from the backend so far.
    #[derive(Default)]
    struct Received {
        events: Vec<BackendEvent>,
        closed: bool,
    }

    /// Runs the backend against `hyprland` and returns everything it sent,
    /// once the channel closes.
    fn events_from(hyprland: &FakeHyprland) -> Vec<BackendEvent> {
        let (tx, rx) = channel::channel();
        let backend = spawn(hyprland.sockets(), tx).expect("backend connects");

        let mut event_loop = EventLoop::<Received>::try_new().unwrap();
        event_loop
            .handle()
            .insert_source(rx, |event, _, received| match event {
                Event::Msg(event) => received.events.push(event),
                Event::Closed => received.closed = true,
            })
            .unwrap();

        let mut received = Received::default();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !received.closed {
            assert!(
                Instant::now() < deadline,
                "channel never closed; got {:?}",
                received.events
            );
            event_loop
                .dispatch(Some(Duration::from_millis(50)), &mut received)
                .unwrap();
        }
        backend.join().unwrap();
        received.events
    }

    /// The Submap stacks the backend sent, in order.
    fn stacks_from(hyprland: &FakeHyprland) -> Vec<BackendEvent> {
        events_from(hyprland)
            .into_iter()
            .filter(|event| matches!(event, BackendEvent::SubmapStackChanged(_)))
            .collect()
    }

    fn bind(
        submap: &str,
        modifiers: &[Modifier],
        key: &str,
        description: Option<&str>,
        action: &str,
    ) -> Bind {
        Bind {
            submap: submap.into(),
            modifiers: modifiers.to_vec(),
            key: key.into(),
            description: description.map(Into::into),
            action: action.into(),
            kind: Kind::Action,
        }
    }

    /// `bind` as a Bind that leaves its Submap.
    fn exiting(bind: Bind) -> Bind {
        Bind {
            kind: Kind::ExitsSubmap,
            ..bind
        }
    }

    /// The Submap, key and kind of every Bind the backend first sends.
    fn kinds_from(hyprland: &FakeHyprland) -> Vec<(String, String, Kind)> {
        let BackendEvent::BindsChanged(binds) = &events_from(hyprland)[0] else {
            panic!("the Binds come first");
        };
        binds
            .iter()
            .map(|bind| (bind.submap.clone(), bind.key.clone(), bind.kind.clone()))
            .collect()
    }

    fn expected(submap: &str, key: &str, kind: Kind) -> (String, String, Kind) {
        (submap.into(), key.into(), kind)
    }

    #[test]
    fn a_submap_bind_inside_a_submap_exits_and_everything_else_is_an_action() {
        let submap = "HL.Dispatcher(submap)";
        let json = binds_json(&[
            hypr_dispatcher_bind("", false, "R", submap),
            hypr_dispatcher_bind("resize", false, "ESCAPE", submap),
            hypr_dispatcher_bind("resize", false, "M", "function: 0x575e3e829010"),
            hypr_dispatcher_bind("resize", false, "LEFT", "HL.Dispatcher(resize)"),
        ]);
        let hyprland = FakeHyprland::start_with_binds(&json, "default", &[] as &[&str]);

        assert_eq!(
            kinds_from(&hyprland),
            [
                expected("", "R", Kind::Action),
                expected("resize", "ESCAPE", Kind::ExitsSubmap),
                expected("resize", "M", Kind::Action),
                expected("resize", "LEFT", Kind::Action),
            ]
        );
    }

    #[test]
    fn a_universal_submap_bind_exits_every_submap_but_not_the_default_layer() {
        let json = binds_json(&[
            hypr_dispatcher_bind("resize", false, "LEFT", "HL.Dispatcher(resize)"),
            hypr_dispatcher_bind("", true, "ESCAPE", "HL.Dispatcher(submap)"),
        ]);
        let hyprland = FakeHyprland::start_with_binds(&json, "default", &[] as &[&str]);

        assert_eq!(
            kinds_from(&hyprland),
            [
                expected("resize", "LEFT", Kind::Action),
                expected("", "ESCAPE", Kind::Action),
                expected("resize", "ESCAPE", Kind::ExitsSubmap),
            ]
        );
    }

    const RECORDED_BINDS: &str = include_str!("hyprland/testdata/binds.json");

    #[test]
    fn startup_sends_the_recorded_binds_then_the_submap() {
        use Modifier::*;
        let hyprland = FakeHyprland::start_with_binds(RECORDED_BINDS, "default", &[] as &[&str]);

        assert_eq!(
            events_from(&hyprland),
            [
                BackendEvent::BindsChanged(vec![
                    bind(
                        "",
                        &[Super],
                        "RETURN",
                        Some("Open Terminal"),
                        "HL.Dispatcher(exec_cmd)"
                    ),
                    bind(
                        "",
                        &[Super, Shift],
                        "E",
                        Some("Open Terminal File Manager"),
                        "HL.Dispatcher(exec_cmd)"
                    ),
                    bind(
                        "",
                        &[Super, Ctrl],
                        "E",
                        Some("Open Emoji Search"),
                        "HL.Dispatcher(exec_cmd)"
                    ),
                    bind(
                        "",
                        &[Super, Shift, Ctrl, Alt],
                        "E",
                        Some("Open File Manager"),
                        "HL.Dispatcher(exec_cmd)"
                    ),
                    bind(
                        "",
                        &[Super, Shift],
                        "R",
                        Some("Resize Submap"),
                        "HL.Dispatcher(submap)"
                    ),
                    bind(
                        "resize",
                        &[],
                        "LEFT",
                        Some("Resize Left"),
                        "HL.Dispatcher(resize)"
                    ),
                    bind(
                        "resize",
                        &[],
                        "M",
                        Some("Maximize Column"),
                        "function: 0x575e3e829010"
                    ),
                    exiting(bind(
                        "resize",
                        &[],
                        "ESCAPE",
                        Some("Exit Submap"),
                        "HL.Dispatcher(submap)"
                    )),
                    bind("", &[Super], "mouse:272", None, "HL.Dispatcher(drag)"),
                    bind("", &[Super], "X", None, "function: 0x575e3dd48f10"),
                ]),
                stack(&[]),
            ]
        );
    }

    #[test]
    fn a_universal_bind_is_in_the_default_layer_and_every_submap() {
        use Modifier::*;
        let json = binds_json(&[
            hypr_bind("", false, 64, "RETURN", 0, "Terminal"),
            hypr_bind("resize", false, 0, "LEFT", 0, "Left"),
            hypr_bind("", true, 65, "Q", 0, "Kill"),
            hypr_bind("layout", false, 0, "H", 0, "Horizontal"),
        ]);
        let hyprland = FakeHyprland::start_with_binds(&json, "default", &[] as &[&str]);

        let exec = "HL.Dispatcher(exec_cmd)";
        assert_eq!(
            events_from(&hyprland)[0],
            BackendEvent::BindsChanged(vec![
                bind("", &[Super], "RETURN", Some("Terminal"), exec),
                bind("resize", &[], "LEFT", Some("Left"), exec),
                bind("", &[Super, Shift], "Q", Some("Kill"), exec),
                bind("resize", &[Super, Shift], "Q", Some("Kill"), exec),
                bind("layout", &[Super, Shift], "Q", Some("Kill"), exec),
                bind("layout", &[], "H", Some("Horizontal"), exec),
            ])
        );
    }

    #[test]
    fn a_keycode_bind_without_a_key_name_is_named_by_its_code() {
        let json = binds_json(&[hypr_bind("resize", false, 0, "", 36, "")]);
        let hyprland = FakeHyprland::start_with_binds(&json, "default", &[] as &[&str]);

        assert_eq!(
            events_from(&hyprland)[0],
            BackendEvent::BindsChanged(vec![bind(
                "resize",
                &[],
                "code:36",
                None,
                "HL.Dispatcher(exec_cmd)"
            )])
        );
    }

    fn stack(names: &[&str]) -> BackendEvent {
        BackendEvent::SubmapStackChanged(names.iter().map(|name| name.to_string()).collect())
    }

    #[test]
    fn entering_a_submap_pushes_it_after_the_default_layer() {
        let hyprland = FakeHyprland::start("default", &["submap>>resize"]);

        assert_eq!(stacks_from(&hyprland), [stack(&[]), stack(&["resize"])]);
    }

    #[test]
    fn re_entering_the_active_submap_sends_nothing() {
        let hyprland = FakeHyprland::start("default", &["submap>>resize", "submap>>resize"]);

        assert_eq!(stacks_from(&hyprland), [stack(&[]), stack(&["resize"])]);
    }

    #[test]
    fn returning_to_the_default_layer_empties_the_stack() {
        let hyprland = FakeHyprland::start("default", &["submap>>resize", "submap>>"]);

        assert_eq!(
            stacks_from(&hyprland),
            [stack(&[]), stack(&["resize"]), stack(&[])]
        );
    }

    #[test]
    fn starting_inside_a_submap_sends_it_first() {
        let hyprland = FakeHyprland::start("layout", &["submap>>layout", "submap>>"]);

        assert_eq!(stacks_from(&hyprland), [stack(&["layout"]), stack(&[])]);
    }

    #[test]
    fn other_events_are_ignored_and_data_starts_after_the_first_separator() {
        let hyprland = FakeHyprland::start(
            "default",
            &[
                "workspace>>2",
                "activewindow>>kitty,~>>fish",
                "not an event",
                "submap>>odd>>name",
            ],
        );

        assert_eq!(stacks_from(&hyprland), [stack(&[]), stack(&["odd>>name"])]);
    }

    /// The focused outputs the backend sent, in order.
    fn outputs_from(hyprland: &FakeHyprland) -> Vec<BackendEvent> {
        events_from(hyprland)
            .into_iter()
            .filter(|event| matches!(event, BackendEvent::FocusedOutputChanged(_)))
            .collect()
    }

    fn focused(name: &str) -> BackendEvent {
        BackendEvent::FocusedOutputChanged(name.into())
    }

    #[test]
    fn startup_sends_the_focused_monitor_before_the_submap() {
        let monitors =
            monitors_json(&[hypr_monitor("DP-1", false), hypr_monitor("HDMI-A-1", true)]);
        let hyprland = FakeHyprland::start_with_monitors(&monitors, &[] as &[&str]);

        assert_eq!(
            events_from(&hyprland)[1..],
            [focused("HDMI-A-1"), stack(&[])]
        );
    }

    #[test]
    fn moving_focus_to_another_monitor_sends_it() {
        let monitors =
            monitors_json(&[hypr_monitor("DP-1", true), hypr_monitor("HDMI-A-1", false)]);
        let hyprland = FakeHyprland::start_with_monitors(
            &monitors,
            &[
                "focusedmon>>HDMI-A-1,2",
                "workspace>>2",
                "focusedmon>>DP-1,1",
            ],
        );

        assert_eq!(
            outputs_from(&hyprland),
            [focused("DP-1"), focused("HDMI-A-1"), focused("DP-1")]
        );
    }

    #[test]
    fn no_focused_monitor_sends_no_output() {
        let monitors = monitors_json(&[hypr_monitor("DP-1", false)]);
        let hyprland = FakeHyprland::start_with_monitors(&monitors, &[] as &[&str]);

        assert_eq!(outputs_from(&hyprland), []);
    }

    /// The Binds the backend sent, in order.
    fn binds_from(hyprland: &FakeHyprland) -> Vec<BackendEvent> {
        events_from(hyprland)
            .into_iter()
            .filter(|event| matches!(event, BackendEvent::BindsChanged(_)))
            .collect()
    }

    /// The Binds sent for a `j/binds` reply of one `exec_cmd` Bind of
    /// `key` in the resize Submap, described as `description`.
    fn resize_bind_reply(key: &str, description: &str) -> (String, BackendEvent) {
        let json = binds_json(&[hypr_bind("resize", false, 0, key, 0, description)]);
        let sent = BackendEvent::BindsChanged(vec![bind(
            "resize",
            &[],
            key,
            Some(description),
            "HL.Dispatcher(exec_cmd)",
        )]);
        (json, sent)
    }

    #[test]
    fn a_reload_fetches_the_binds_again_and_sends_the_new_ones() {
        let (before, sent_before) = resize_bind_reply("LEFT", "Left");
        let (after, sent_after) = resize_bind_reply("RIGHT", "Right");
        let hyprland =
            FakeHyprland::start_reloading(&[&before, &after], &["default"], &["configreloaded>>"]);

        assert_eq!(binds_from(&hyprland), [sent_before, sent_after]);
        assert_eq!(hyprland.times_asked("j/binds"), 2);
    }

    #[test]
    fn a_reload_that_leaves_the_binds_alone_sends_nothing() {
        let (binds, sent) = resize_bind_reply("LEFT", "Left");
        let hyprland =
            FakeHyprland::start_reloading(&[&binds], &["default"], &["configreloaded>>"]);

        assert_eq!(binds_from(&hyprland), [sent]);
        assert_eq!(hyprland.times_asked("j/binds"), 2);
    }

    #[test]
    fn a_reload_queries_the_submap_again_and_sends_a_change() {
        let hyprland =
            FakeHyprland::start_reloading(&["[]"], &["resize", "default"], &["configreloaded>>"]);

        assert_eq!(stacks_from(&hyprland), [stack(&["resize"]), stack(&[])]);
        assert_eq!(hyprland.times_asked("submap"), 2);
    }

    #[test]
    fn a_reload_in_the_same_submap_sends_no_stack() {
        let hyprland = FakeHyprland::start_reloading(&["[]"], &["resize"], &["configreloaded>>"]);

        assert_eq!(stacks_from(&hyprland), [stack(&["resize"])]);
    }

    #[test]
    fn a_line_that_is_not_utf8_does_not_end_the_stream() {
        let hyprland = FakeHyprland::start(
            "default",
            &[b"activewindow>>kitty,caf\xe9".as_slice(), b"submap>>resize"],
        );

        assert_eq!(stacks_from(&hyprland), [stack(&[]), stack(&["resize"])]);
    }
}
