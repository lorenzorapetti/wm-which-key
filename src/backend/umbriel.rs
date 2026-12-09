//! The Umbriel backend: newline-delimited JSON on Umbriel's IPC socket.

use std::ffi::OsString;
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::thread::{self, JoinHandle};

use calloop::channel::Sender;
use serde::Deserialize;

use super::BackendEvent;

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
const SUBSCRIBE: &[u8] = b"{\"cmd\":\"subscribe\",\"events\":[\"submap\"]}\n";

/// One line of Umbriel's event stream, keeping only what the backend
/// reads.
#[derive(Deserialize)]
#[serde(tag = "event", content = "data", rename_all = "snake_case")]
enum Message {
    /// The top of the Submap stack, or None in the default layer.
    Submap(Option<String>),
}

/// Connects to the IPC socket at `socket`, subscribes and starts the
/// backend thread. The thread sends the Submap stack as Umbriel reports
/// it, first its current state, and ends when the socket closes, which
/// drops `tx` and closes the channel.
pub fn spawn(socket: PathBuf, tx: Sender<BackendEvent>) -> io::Result<JoinHandle<()>> {
    let mut stream = UnixStream::connect(socket)?;
    stream.write_all(SUBSCRIBE)?;
    thread::Builder::new()
        .name("umbriel-backend".into())
        .spawn(move || forward_changes(stream, &tx))
}

/// Reads Umbriel's event stream from `stream` and sends each new Submap
/// stack on `tx`, until the stream ends or the main loop has gone.
fn forward_changes(stream: UnixStream, tx: &Sender<BackendEvent>) {
    // None until Umbriel sends its current state, which is always sent on.
    let mut stack: Option<Vec<String>> = None;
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
        // Replies and the other families are not events the backend reads.
        let Ok(Message::Submap(top)) = serde_json::from_slice(&bytes) else {
            continue;
        };
        let next = rebuild(stack.as_deref().unwrap_or_default(), top);
        if stack.as_ref() == Some(&next) {
            continue;
        }
        stack = Some(next.clone());
        // A send fails only once the main loop has gone, so stop with it.
        if tx.send(BackendEvent::SubmapStackChanged(next)).is_err() {
            return;
        }
    }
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
    fn it_subscribes_to_the_submap_family() {
        let umbriel = FakeUmbriel::start(&[]);

        events_from(&umbriel);

        assert_eq!(
            umbriel.received().as_deref(),
            Some("{\"cmd\":\"subscribe\",\"events\":[\"submap\"]}\n")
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

    #[test]
    fn the_socket_closing_ends_the_backend() {
        let umbriel = FakeUmbriel::start(&[r#"{"event":"submap","data":"resize"}"#]);

        // events_from returns only once the channel has closed.
        assert_eq!(events_from(&umbriel), [stack(&["resize"])]);
    }
}
