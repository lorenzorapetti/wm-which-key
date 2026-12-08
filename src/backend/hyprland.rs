//! The Hyprland backend: speaks Hyprland's IPC sockets directly.

use std::ffi::OsString;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::thread::{self, JoinHandle};

use calloop::channel::Sender;

use super::BackendEvent;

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
        .spawn(move || forward_submap_changes(&sockets, events, &tx))
}

fn forward_submap_changes(sockets: &Sockets, events: UnixStream, tx: &Sender<BackendEvent>) {
    // A send fails only once the main loop has gone, so stop with it.
    let send = |stack: &[String]| {
        tx.send(BackendEvent::SubmapStackChanged(stack.to_vec()))
            .is_ok()
    };

    let mut stack = sockets.current_stack().unwrap_or_else(|e| {
        eprintln!("wm-which-key: could not query the current Hyprland submap: {e}");
        Vec::new()
    });
    if !send(&stack) {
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
        if event == "submap" {
            // Hyprland repeats the event when the active Submap is entered
            // again; only a real change is worth sending.
            let next = stack_of(data);
            if next == stack {
                continue;
            }
            stack = next;
            if !send(&stack) {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use calloop::EventLoop;
    use calloop::channel::{self, Event};

    use super::*;
    use crate::testing::FakeHyprland;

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

    fn stack(names: &[&str]) -> BackendEvent {
        BackendEvent::SubmapStackChanged(names.iter().map(|name| name.to_string()).collect())
    }

    #[test]
    fn entering_a_submap_pushes_it_after_the_default_layer() {
        let hyprland = FakeHyprland::start("default", &["submap>>resize"]);

        assert_eq!(events_from(&hyprland), [stack(&[]), stack(&["resize"])]);
    }

    #[test]
    fn re_entering_the_active_submap_sends_nothing() {
        let hyprland = FakeHyprland::start("default", &["submap>>resize", "submap>>resize"]);

        assert_eq!(events_from(&hyprland), [stack(&[]), stack(&["resize"])]);
    }

    #[test]
    fn returning_to_the_default_layer_empties_the_stack() {
        let hyprland = FakeHyprland::start("default", &["submap>>resize", "submap>>"]);

        assert_eq!(
            events_from(&hyprland),
            [stack(&[]), stack(&["resize"]), stack(&[])]
        );
    }

    #[test]
    fn starting_inside_a_submap_sends_it_first() {
        let hyprland = FakeHyprland::start("layout", &["submap>>layout", "submap>>"]);

        assert_eq!(events_from(&hyprland), [stack(&["layout"]), stack(&[])]);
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
                "configreloaded>>",
            ],
        );

        assert_eq!(events_from(&hyprland), [stack(&[]), stack(&["odd>>name"])]);
    }

    #[test]
    fn a_line_that_is_not_utf8_does_not_end_the_stream() {
        let hyprland = FakeHyprland::start(
            "default",
            &[b"activewindow>>kitty,caf\xe9".as_slice(), b"submap>>resize"],
        );

        assert_eq!(events_from(&hyprland), [stack(&[]), stack(&["resize"])]);
    }
}
