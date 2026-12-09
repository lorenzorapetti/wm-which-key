//! The Umbriel backend: newline-delimited JSON on Umbriel's IPC socket.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use calloop::channel::Sender;
use serde::Deserialize;

use super::{BackendEvent, Bind, Kind, Modifier};

/// Where Umbriel's IPC socket is, from the environment as read by `var`:
/// `$UMBRIEL_SOCKET`, else `$XDG_RUNTIME_DIR/umbriel-$WAYLAND_DISPLAY.sock`.
/// A variable set to the empty string counts as unset. None when neither
/// can be made.
pub fn socket_path(var: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let var = |name: &str| var(name).filter(|value| !value.is_empty());
    if let Some(socket) = var("UMBRIEL_SOCKET") {
        return Some(socket.into());
    }
    let (runtime_dir, display) = (var("XDG_RUNTIME_DIR")?, var("WAYLAND_DISPLAY")?);
    let mut name = OsString::from("umbriel-");
    name.push(display);
    name.push(".sock");
    Some(Path::new(&runtime_dir).join(name))
}

/// The subscription the backend asks for. Umbriel answers it with the
/// current state of each family, then a full snapshot on every change.
pub(crate) const SUBSCRIBE: &[u8] =
    b"{\"cmd\":\"subscribe\",\"events\":[\"submap\",\"outputs\"]}\n";

/// The request for the effective `[keybinds]` table, as Umbriel merges it
/// from the config file, its includes and runtime overrides.
pub(crate) const CONFIG_GET_KEYBINDS: &[u8] = b"{\"cmd\":\"config-get\",\"args\":[\"keybinds\"]}\n";

/// Umbriel's reply to a request.
#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Reply<T> {
    Ok(T),
    Err(String),
}

/// The value `config-get` replies with, keeping only what the backend
/// reads.
#[derive(Deserialize)]
struct ConfigValue<T> {
    value: T,
}

/// One entry of the `[keybinds]` table: the action text, or a table
/// holding it.
#[derive(Deserialize)]
#[serde(untagged)]
enum WrittenBind {
    Action(String),
    Table {
        action: Option<String>,
        /// The action run on release; a table may have only this one.
        release: Option<String>,
        /// The Submap transition applied after the action.
        submap: Option<String>,
    },
}

/// What the effective `[keybinds]` table holds for the backend.
struct Keybinds {
    /// Every Bind the backend can read.
    binds: Vec<Bind>,
    /// The written key combinations left out for naming a modifier
    /// Umbriel does not have.
    unreadable: Vec<String>,
}

/// The effective `[keybinds]` table, asked on a connection of its own,
/// since Umbriel reads one request per connection.
fn keybinds(socket: &Path) -> io::Result<Keybinds> {
    let mut stream = UnixStream::connect(socket)?;
    // An Umbriel that never replies must not stall the event stream the
    // fetch runs between.
    stream.set_read_timeout(Some(FETCH_TIMEOUT))?;
    stream.write_all(CONFIG_GET_KEYBINDS)?;
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line)?;
    let table = match serde_json::from_str(&line)? {
        Reply::<ConfigValue<BTreeMap<String, WrittenBind>>>::Ok(table) => table.value,
        Reply::Err(e) => return Err(io::Error::other(e)),
    };
    let mut binds = Vec::new();
    let mut unreadable = Vec::new();
    for (key, written) in table {
        match bind(&key, written) {
            Some(bind) => binds.push(bind),
            None => unreadable.push(key),
        }
    }
    Ok(Keybinds {
        binds: effective_binds(binds),
        unreadable,
    })
}

/// How long a fetch of the Binds waits for Umbriel's reply.
const FETCH_TIMEOUT: Duration = Duration::from_secs(2);

/// Fetches the Binds from Umbriel's socket and sends them to the main
/// loop, remembering what it last made of them so that each fetch reports
/// only what changed.
struct BindsFetcher {
    socket: PathBuf,
    tx: Sender<BackendEvent>,
    /// The Binds last sent, None before any.
    sent: Option<Vec<Bind>>,
    /// The key combinations last warned of as having an unknown modifier.
    unreadable: Vec<String>,
    /// What the last fetch failed with, None when it succeeded.
    error: Option<String>,
}

impl BindsFetcher {
    fn new(socket: PathBuf, tx: Sender<BackendEvent>) -> Self {
        Self {
            socket,
            tx,
            sent: None,
            unreadable: Vec::new(),
            error: None,
        }
    }

    /// Sends `event` to the main loop. False once it has gone.
    fn send(&self, event: BackendEvent) -> bool {
        self.tx.send(event).is_ok()
    }

    /// Fetches the Binds and sends them when they differ from those last
    /// sent. Since this runs on every Submap entered, unlike Hyprland's
    /// fetch on a reload, a failure or a Bind left out is logged once, not
    /// again on each fetch that repeats it. False once the main loop has
    /// gone.
    fn refresh(&mut self) -> bool {
        let Keybinds { binds, unreadable } = match keybinds(&self.socket) {
            Ok(keybinds) => keybinds,
            Err(e) => {
                let e = e.to_string();
                if self.error.as_ref() != Some(&e) {
                    eprintln!("wm-which-key: could not fetch the Umbriel Binds: {e}");
                    self.error = Some(e);
                }
                return true;
            }
        };
        self.error = None;
        if unreadable != self.unreadable {
            if !unreadable.is_empty() {
                eprintln!(
                    "wm-which-key: left out Umbriel Binds with an unknown modifier: {}",
                    unreadable.join(", ")
                );
            }
            self.unreadable = unreadable;
        }
        if self.sent.as_ref() == Some(&binds) {
            return true;
        }
        self.sent = Some(binds.clone());
        self.send(BackendEvent::BindsChanged(binds))
    }
}

/// The Bind written `key` = `written`, where `key` is a key combination
/// such as `Mod+H`, prefixed `submap[name],` for a Bind inside a Submap.
/// None when the combination names a modifier Umbriel does not have.
fn bind(key: &str, written: WrittenBind) -> Option<Bind> {
    let (action, submap_after) = match written {
        WrittenBind::Action(action) => (action, None),
        WrittenBind::Table {
            action,
            release,
            submap,
        } => (action.or(release).unwrap_or_default(), submap),
    };
    let (submap, combo) = key
        .strip_prefix("submap[")
        .and_then(|rest| rest.split_once("],"))
        .unwrap_or(("", key));
    let mut parts: Vec<&str> = combo.split('+').collect();
    let key = parts.pop()?;
    let mut modifiers = parts
        .into_iter()
        .map(modifier)
        .collect::<Option<Vec<_>>>()?;
    modifiers.sort();
    modifiers.dedup();
    Some(Bind {
        submap: submap.to_owned(),
        modifiers,
        // A modifier bound alone; `Mod` is Super as it is in a combination.
        key: if key.eq_ignore_ascii_case("mod") {
            "Super".to_owned()
        } else {
            key.to_owned()
        },
        description: None,
        kind: kind(&action, submap_after.as_deref()),
        action,
    })
}

/// Folds the default layer's exits into every Submap, as Umbriel matches
/// them anywhere as emergency exits. The Submaps are those the Binds live
/// in or enter. A Submap's own Bind on the same keys wins, so it gets no
/// copy there.
fn effective_binds(binds: Vec<Bind>) -> Vec<Bind> {
    let mut submaps: Vec<&str> = Vec::new();
    for bind in &binds {
        let entered = match &bind.kind {
            Kind::EntersSubmap(submap) => Some(submap.as_str()),
            _ => None,
        };
        for submap in [Some(bind.submap.as_str()), entered].into_iter().flatten() {
            if !submap.is_empty() && !submaps.contains(&submap) {
                submaps.push(submap);
            }
        }
    }
    let folded: Vec<Bind> = binds
        .iter()
        .filter(|bind| bind.submap.is_empty() && bind.kind == Kind::ExitsSubmap)
        .flat_map(|exit| {
            submaps
                .iter()
                .filter(|&&submap| {
                    !binds
                        .iter()
                        .any(|bind| bind.submap == submap && bind.combo() == exit.combo())
                })
                .map(|&submap| Bind {
                    submap: submap.to_owned(),
                    ..exit.clone()
                })
        })
        .collect();
    binds.into_iter().chain(folded).collect()
}

/// What a Bind running `action`, then the Submap transition
/// `submap_after`, does to the Submap stack. `submap reset` leaves the
/// Submap; `submap <name>`, or a `submap_after` other than `reset`,
/// enters `<name>`. A `submap_after` of `reset` makes a one-shot command,
/// an Action.
fn kind(action: &str, submap_after: Option<&str>) -> Kind {
    match action.strip_prefix("submap ").map(str::trim) {
        Some("reset") => Kind::ExitsSubmap,
        Some(submap) => Kind::EntersSubmap(submap.to_owned()),
        None => match submap_after {
            Some(submap) if submap != "reset" => Kind::EntersSubmap(submap.to_owned()),
            _ => Kind::Action,
        },
    }
}

/// The modifier Umbriel names `name`, whatever its case. `Mod` is taken
/// as Super, its default in a native session.
fn modifier(name: &str) -> Option<Modifier> {
    match name.to_ascii_lowercase().as_str() {
        "mod" | "super" | "logo" | "win" => Some(Modifier::Super),
        "shift" => Some(Modifier::Shift),
        "ctrl" | "control" => Some(Modifier::Ctrl),
        "alt" => Some(Modifier::Alt),
        _ => None,
    }
}

/// One line of Umbriel's event stream, keeping only what the backend
/// reads.
#[derive(Deserialize)]
#[serde(tag = "event", content = "data", rename_all = "snake_case")]
enum Message {
    /// The top of the Submap stack, or None in the default layer.
    Submap(Option<String>),
    /// Every connected output, including disabled ones.
    Outputs(Vec<Output>),
}

/// One entry of the `outputs` snapshot, keeping only what the backend
/// reads.
#[derive(Deserialize)]
struct Output {
    /// The connector name, such as `DP-1`.
    name: String,
    focused: bool,
}

/// Connects to the IPC socket at `socket`, subscribes and starts the
/// backend thread. The thread sends the Binds, then the Submap stack and
/// the focused output as Umbriel reports them, first their current state,
/// and ends when the socket closes, which drops `tx` and closes the
/// channel. On each Submap entered it fetches the Binds again and sends
/// them if they changed.
pub fn spawn(socket: PathBuf, tx: Sender<BackendEvent>) -> io::Result<JoinHandle<()>> {
    // Subscribe before asking for the Binds, so that no change made in
    // between is lost.
    let mut stream = UnixStream::connect(&socket)?;
    stream.write_all(SUBSCRIBE)?;
    thread::Builder::new()
        .name("umbriel-backend".into())
        .spawn(move || {
            // Binds go first, so that the first Submap already has them.
            let mut fetcher = BindsFetcher::new(socket, tx);
            if fetcher.refresh() {
                forward_changes(stream, &mut fetcher)
            }
        })
}

/// Reads Umbriel's event stream from `stream` and sends each new Submap
/// stack and focused output through `fetcher`, until the stream ends or
/// the main loop has gone.
///
/// Umbriel reports the Submap before the outputs in its current state,
/// whatever order the subscription names them in. So unlike Hyprland, a
/// daemon started inside a Submap with a 0 ms delay shows its first Popup
/// where the compositor puts it; any other delay outlasts the gap.
fn forward_changes(stream: UnixStream, fetcher: &mut BindsFetcher) {
    // None until Umbriel sends its current state, which is always sent on.
    let mut stack: Option<Vec<String>> = None;
    // The output last sent as focused, None before any.
    let mut focused: Option<String> = None;
    let mut lines = BufReader::new(stream);
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        match lines.read_until(b'\n', &mut bytes) {
            Ok(0) => return,
            Ok(_) => {}
            Err(e) => {
                eprintln!("wm-which-key: reading Umbriel events failed: {e}");
                return;
            }
        }
        // Replies and the families the backend does not read are skipped.
        let Ok(message) = serde_json::from_slice(&bytes) else {
            continue;
        };
        let sent = match message {
            Message::Submap(top) => follow_submap(&mut stack, top, fetcher),
            Message::Outputs(outputs) => follow_focus(&mut focused, outputs, fetcher),
        };
        // A send fails only once the main loop has gone, so stop with it.
        if !sent {
            return;
        }
    }
}

/// Sends the Submap stack `stack` becomes once Umbriel reports `top`,
/// unless it is unchanged. On each Submap entered the Binds are fetched
/// again after the stack is sent, so that the Popup first shows the Binds
/// it already has and is redrawn only if they changed. False once the
/// main loop has gone.
fn follow_submap(
    stack: &mut Option<Vec<String>>,
    top: Option<String>,
    fetcher: &mut BindsFetcher,
) -> bool {
    let next = rebuild(stack.as_deref().unwrap_or_default(), top);
    if stack.as_ref() == Some(&next) {
        return true;
    }
    // A Submap is entered when the stack grows; leaving one shrinks it.
    let entered = next.len() > stack.as_ref().map_or(0, Vec::len);
    *stack = Some(next.clone());
    fetcher.send(BackendEvent::SubmapStackChanged(next)) && (!entered || fetcher.refresh())
}

/// Sends the output focused in the snapshot `outputs` when it differs
/// from `focused`, the one last sent. Most snapshots change something
/// other than focus; with no output focused, the Popup stays where it
/// was. False once the main loop has gone.
fn follow_focus(
    focused: &mut Option<String>,
    outputs: Vec<Output>,
    fetcher: &BindsFetcher,
) -> bool {
    let Some(output) = outputs.into_iter().find(|output| output.focused) else {
        return true;
    };
    if focused.as_ref() == Some(&output.name) {
        return true;
    }
    *focused = Some(output.name.clone());
    fetcher.send(BackendEvent::FocusedOutputChanged(output.name))
}

/// The Submap stack after Umbriel reports `top` as its new top, given the
/// stack before. Umbriel reports only the top, so a name just below the
/// top reads as leaving the top Submap, and any other name as entering it.
/// So entering the grandparent's name reads as leaving, and entering a
/// Submap named like the top one is not seen at all.
fn rebuild(stack: &[String], top: Option<String>) -> Vec<String> {
    let Some(top) = top else {
        return Vec::new();
    };
    match stack {
        [.., current] if *current == top => stack.to_vec(),
        [enclosing @ .., parent, _] if *parent == top => {
            let mut stack = enclosing.to_vec();
            stack.push(top);
            stack
        }
        _ => {
            let mut stack = stack.to_vec();
            stack.push(top);
            stack
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use calloop::EventLoop;
    use calloop::channel::{self, Event};

    use super::*;
    use crate::testing::FakeUmbriel;

    /// What the main loop has received from the backend so far.
    #[derive(Default)]
    struct Received {
        events: Vec<BackendEvent>,
        closed: bool,
    }

    /// Runs the backend against `umbriel` and returns everything it sent,
    /// once the channel closes.
    fn events_from(umbriel: &FakeUmbriel) -> Vec<BackendEvent> {
        let (tx, rx) = channel::channel();
        let backend = spawn(umbriel.socket(), tx).expect("backend connects");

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

    /// An environment holding only `vars`.
    fn env(vars: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> {
        let vars: Vec<(String, OsString)> = vars
            .iter()
            .map(|&(name, value)| (name.into(), value.into()))
            .collect();
        move |name| {
            vars.iter()
                .find(|(known, _)| known == name)
                .map(|(_, value)| value.clone())
        }
    }

    #[test]
    fn the_socket_is_umbriel_socket_when_set() {
        let var = env(&[
            ("UMBRIEL_SOCKET", "/tmp/umbriel.sock"),
            ("XDG_RUNTIME_DIR", "/run/user/1000"),
            ("WAYLAND_DISPLAY", "wayland-1"),
        ]);

        assert_eq!(socket_path(var), Some("/tmp/umbriel.sock".into()));
    }

    #[test]
    fn the_socket_falls_back_to_the_wayland_display_one() {
        let var = env(&[
            ("UMBRIEL_SOCKET", ""),
            ("XDG_RUNTIME_DIR", "/run/user/1000"),
            ("WAYLAND_DISPLAY", "wayland-1"),
        ]);

        assert_eq!(
            socket_path(var),
            Some("/run/user/1000/umbriel-wayland-1.sock".into())
        );
    }

    #[test]
    fn no_socket_without_a_wayland_display() {
        assert_eq!(
            socket_path(env(&[("XDG_RUNTIME_DIR", "/run/user/1000")])),
            None
        );
    }

    /// The Submap stack event for `names`, outermost first.
    fn stack(names: &[&str]) -> BackendEvent {
        BackendEvent::SubmapStackChanged(names.iter().map(|name| name.to_string()).collect())
    }

    #[test]
    fn entering_and_leaving_nested_submaps_rebuilds_the_stack() {
        let umbriel = FakeUmbriel::start(&[
            r#"{"event":"submap","data":null}"#,
            r#"{"event":"submap","data":"launch"}"#,
            r#"{"event":"submap","data":"web"}"#,
            r#"{"event":"submap","data":"launch"}"#,
            r#"{"event":"submap","data":null}"#,
        ]);

        assert_eq!(
            events_from(&umbriel),
            [
                stack(&[]),
                stack(&["launch"]),
                stack(&["launch", "web"]),
                stack(&["launch"]),
                stack(&[]),
            ]
        );
    }

    #[test]
    fn it_subscribes_to_the_submap_and_outputs_families() {
        let umbriel = FakeUmbriel::start(&[]);

        events_from(&umbriel);

        let subscription = "{\"cmd\":\"subscribe\",\"events\":[\"submap\",\"outputs\"]}\n";
        assert!(
            umbriel
                .received()
                .iter()
                .any(|request| request == subscription),
            "{:?}",
            umbriel.received()
        );
    }

    #[test]
    fn entering_the_grandparents_name_reads_as_leaving() {
        let umbriel = FakeUmbriel::start(&[
            r#"{"event":"submap","data":null}"#,
            r#"{"event":"submap","data":"a"}"#,
            r#"{"event":"submap","data":"b"}"#,
            r#"{"event":"submap","data":"c"}"#,
            r#"{"event":"submap","data":"b"}"#,
        ]);

        assert_eq!(
            events_from(&umbriel),
            [
                stack(&[]),
                stack(&["a"]),
                stack(&["a", "b"]),
                stack(&["a", "b", "c"]),
                stack(&["a", "b"]),
            ]
        );
    }

    #[test]
    fn starting_inside_a_submap_knows_only_the_top_until_the_default_layer() {
        let umbriel = FakeUmbriel::start(&[
            r#"{"event":"submap","data":"web"}"#,
            r#"{"event":"submap","data":"launch"}"#,
            r#"{"event":"submap","data":null}"#,
            r#"{"event":"submap","data":"launch"}"#,
        ]);

        assert_eq!(
            events_from(&umbriel),
            [
                stack(&["web"]),
                stack(&["web", "launch"]),
                stack(&[]),
                stack(&["launch"]),
            ]
        );
    }

    /// The focused output event for `name`.
    fn focused(name: &str) -> BackendEvent {
        BackendEvent::FocusedOutputChanged(name.into())
    }

    #[test]
    fn the_focused_output_is_sent_when_focus_moves_to_another() {
        // Recorded from a live Umbriel 1.0.0: two outputs created, then
        // focus moved to the next one. Most snapshots change something
        // other than focus.
        let lines: Vec<&str> = include_str!("umbriel/testdata/outputs.jsonl")
            .lines()
            .collect();
        let umbriel = FakeUmbriel::start(&lines);

        assert_eq!(
            events_from(&umbriel),
            [focused("HEADLESS-1"), focused("DP-7")]
        );
    }

    #[test]
    fn a_snapshot_with_no_output_focused_sends_nothing() {
        let umbriel = FakeUmbriel::start(&[
            r#"{"event":"outputs","data":[{"name":"DP-1","focused":true}]}"#,
            r#"{"event":"outputs","data":[{"name":"DP-1","focused":false}]}"#,
            r#"{"event":"outputs","data":[{"name":"DP-1","focused":true}]}"#,
        ]);

        assert_eq!(events_from(&umbriel), [focused("DP-1")]);
    }

    #[test]
    fn replies_and_other_events_are_ignored() {
        let umbriel = FakeUmbriel::start(&[
            r#"{"ok":null}"#,
            r#"{"event":"submap","data":null}"#,
            r#"{"event":"outputs","data":[]}"#,
            "not json",
            r#"{"event":"submap","data":"resize"}"#,
        ]);

        assert_eq!(events_from(&umbriel), [stack(&[]), stack(&["resize"])]);
    }

    /// A Bind of the default layer with no kind of its own.
    fn action(modifiers: &[Modifier], key: &str, action: &str) -> Bind {
        Bind {
            submap: String::new(),
            modifiers: modifiers.to_vec(),
            key: key.into(),
            description: None,
            action: action.into(),
            kind: Kind::Action,
        }
    }

    /// The Binds the backend sends for the `config-get keybinds` reply
    /// `reply`.
    fn binds_from(reply: &str) -> Vec<BackendEvent> {
        let umbriel =
            FakeUmbriel::start_with_keybinds(reply, &[r#"{"event":"submap","data":null}"#]);
        events_from(&umbriel)
            .into_iter()
            .filter(|event| matches!(event, BackendEvent::BindsChanged(_)))
            .collect()
    }

    #[test]
    fn keybinds_become_binds_with_their_modifiers_key_and_action() {
        let reply = concat!(
            r#"{"ok":{"override":false,"value":{"#,
            r#""Mod+Shift+Return":{"action":"spawn kitty","repeat":false},"#,
            r#""Ctrl+Alt+Super+Q":"window-close"}}}"#,
        );

        assert_eq!(
            binds_from(reply),
            [BackendEvent::BindsChanged(vec![
                action(
                    &[Modifier::Super, Modifier::Ctrl, Modifier::Alt],
                    "Q",
                    "window-close"
                ),
                action(&[Modifier::Super, Modifier::Shift], "Return", "spawn kitty"),
            ])]
        );
    }

    #[test]
    fn a_submap_prefix_puts_the_bind_in_that_submap() {
        let reply =
            r#"{"ok":{"override":false,"value":{"submap[resize],Shift+L":"window-close"}}}"#;

        assert_eq!(
            binds_from(reply),
            [BackendEvent::BindsChanged(vec![Bind {
                submap: "resize".into(),
                ..action(&[Modifier::Shift], "L", "window-close")
            }])]
        );
    }

    /// The Binds of the one BindsChanged the backend sends for `reply`.
    fn only_binds(reply: &str) -> Vec<Bind> {
        match binds_from(reply).as_slice() {
            [BackendEvent::BindsChanged(binds)] => binds.clone(),
            events => panic!("expected one BindsChanged, got {events:?}"),
        }
    }

    /// The kind of each Bind the backend sends for `reply`, by key.
    fn kinds_from(reply: &str) -> Vec<(String, Kind)> {
        only_binds(reply)
            .into_iter()
            .map(|bind| (bind.key, bind.kind))
            .collect()
    }

    #[test]
    fn the_action_text_and_submap_field_decide_the_kind() {
        let reply = concat!(
            r#"{"ok":{"override":false,"value":{"#,
            r#""submap[resize],A":"submap reset","#,
            r#""submap[resize],B":"submap move","#,
            r#""submap[resize],C":{"action":"spawn grim -g region.png","submap":"region"},"#,
            r#""submap[resize],D":{"action":"spawn grim shot.png","submap":"reset"},"#,
            r#""submap[resize],E":{"release":"submap reset"},"#,
            r#""submap[resize],F":"window-close"}}}"#,
        );

        assert_eq!(
            kinds_from(reply),
            [
                ("A".to_owned(), Kind::ExitsSubmap),
                ("B".to_owned(), Kind::EntersSubmap("move".into())),
                ("C".to_owned(), Kind::EntersSubmap("region".into())),
                ("D".to_owned(), Kind::Action),
                ("E".to_owned(), Kind::ExitsSubmap),
                ("F".to_owned(), Kind::Action),
            ]
        );
    }

    #[test]
    fn default_layer_exits_are_folded_into_every_submap() {
        let reply = concat!(
            r#"{"ok":{"override":false,"value":{"#,
            r#""Escape":"submap reset","#,
            r#""Mod+R":"submap resize","#,
            r#""Mod+S":{"action":"spawn grim","submap":"capture"},"#,
            r#""submap[resize],H":"window-close","#,
            r#""submap[web],Escape":{"action":"submap reset","repeat":false}}}}"#,
        );
        let binds = only_binds(reply);
        let exits = |submap: &str| -> Vec<&Bind> {
            binds
                .iter()
                .filter(|bind| bind.submap == submap && bind.kind == Kind::ExitsSubmap)
                .collect()
        };
        let escape = |submap: &str| Bind {
            submap: submap.into(),
            kind: Kind::ExitsSubmap,
            ..action(&[], "Escape", "submap reset")
        };

        // Into the Submaps the Binds live in and those they enter; a
        // Submap's own Bind on the same keys wins.
        assert_eq!(exits(""), [&escape("")]);
        assert_eq!(exits("resize"), [&escape("resize")]);
        assert_eq!(exits("capture"), [&escape("capture")]);
        assert_eq!(exits("web"), [&escape("web")]);
        assert_eq!(binds.len(), 7, "{binds:#?}");
    }

    /// The keys and kinds of the Binds in `submap`, as sent for the reply
    /// recorded from a live Umbriel 1.0.0.
    fn recorded(submap: &str) -> Vec<(Vec<Modifier>, String, Kind)> {
        only_binds(include_str!("umbriel/testdata/keybinds.json"))
            .into_iter()
            .filter(|bind| bind.submap == submap)
            .map(|bind| (bind.modifiers, bind.key, bind.kind))
            .collect()
    }

    #[test]
    fn a_recorded_reply_gives_each_submap_its_binds() {
        use Modifier::*;
        let key = |modifiers: &[Modifier], key: &str, kind: Kind| {
            (modifiers.to_vec(), key.to_owned(), kind)
        };

        assert_eq!(
            recorded("screencapture"),
            [
                key(&[], "1", Kind::Action),
                key(&[], "2", Kind::EntersSubmap("region".into())),
                key(&[], "Escape", Kind::ExitsSubmap),
                key(&[Super], "X", Kind::ExitsSubmap),
            ]
        );
        assert_eq!(
            recorded("resize"),
            [
                key(&[Ctrl, Alt], "W", Kind::EntersSubmap("web".into())),
                key(&[Ctrl], "Left", Kind::Action),
                key(&[], "H", Kind::Action),
                key(&[], "Return", Kind::ExitsSubmap),
                key(&[Shift], "L", Kind::Action),
                key(&[], "Escape", Kind::ExitsSubmap),
            ]
        );
        assert_eq!(recorded("region"), [key(&[], "Escape", Kind::ExitsSubmap)]);
    }

    #[test]
    fn a_modifier_bound_alone_is_its_own_key() {
        let reply = r#"{"ok":{"override":false,"value":{"Mod":"spawn noctalia msg panel-toggle launcher"}}}"#;

        assert_eq!(
            only_binds(reply),
            [action(
                &[],
                "Super",
                "spawn noctalia msg panel-toggle launcher"
            )]
        );
    }

    /// A `config-get keybinds` reply holding only `Mod+Q` = `action`.
    fn keybinds_reply(action: &str) -> String {
        format!(r#"{{"ok":{{"override":false,"value":{{"Mod+Q":"{action}"}}}}}}"#)
    }

    #[test]
    fn entering_a_submap_fetches_the_binds_again() {
        let reply = keybinds_reply("window-close");
        let umbriel = FakeUmbriel::start_reloading(
            &[&reply],
            &[
                r#"{"event":"submap","data":null}"#,
                r#"{"event":"submap","data":"resize"}"#,
                r#"{"event":"submap","data":null}"#,
                r#"{"event":"submap","data":"launch"}"#,
                r#"{"event":"submap","data":"web"}"#,
                r#"{"event":"submap","data":"launch"}"#,
            ],
        );

        events_from(&umbriel);

        // Once at startup, then once for each Submap entered, not left.
        assert_eq!(umbriel.times_asked(CONFIG_GET_KEYBINDS), 4);
    }

    /// The Binds event for a reply holding only `Mod+Q` = `action`.
    fn binds_of(text: &str) -> BackendEvent {
        BackendEvent::BindsChanged(vec![action(&[Modifier::Super], "Q", text)])
    }

    #[test]
    fn an_identical_reply_on_entering_a_submap_sends_nothing() {
        let reply = keybinds_reply("window-close");
        let umbriel = FakeUmbriel::start_reloading(
            &[&reply],
            &[
                r#"{"event":"submap","data":null}"#,
                r#"{"event":"submap","data":"resize"}"#,
            ],
        );

        assert_eq!(
            events_from(&umbriel),
            [binds_of("window-close"), stack(&[]), stack(&["resize"])]
        );
    }

    #[test]
    fn a_changed_reply_on_entering_a_submap_sends_the_new_binds_after_the_stack() {
        let (before, after) = (keybinds_reply("window-close"), keybinds_reply("quit"));
        let umbriel = FakeUmbriel::start_reloading(
            &[&before, &after],
            &[
                r#"{"event":"submap","data":null}"#,
                r#"{"event":"submap","data":"resize"}"#,
                r#"{"event":"submap","data":null}"#,
                r#"{"event":"submap","data":"resize"}"#,
            ],
        );

        assert_eq!(
            events_from(&umbriel),
            [
                binds_of("window-close"),
                stack(&[]),
                stack(&["resize"]),
                binds_of("quit"),
                stack(&[]),
                stack(&["resize"]),
            ]
        );
    }

    #[test]
    fn without_a_keybinds_table_no_binds_are_sent() {
        let umbriel = FakeUmbriel::start(&[r#"{"event":"submap","data":"resize"}"#]);

        assert_eq!(events_from(&umbriel), [stack(&["resize"])]);
    }

    #[test]
    fn the_socket_closing_ends_the_backend() {
        let umbriel = FakeUmbriel::start(&[r#"{"event":"submap","data":"resize"}"#]);

        // events_from returns only once the channel has closed.
        assert_eq!(events_from(&umbriel), [stack(&["resize"])]);
    }
}
