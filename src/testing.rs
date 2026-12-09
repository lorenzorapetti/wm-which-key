//! Test doubles for compositor sockets.
//!
//! A fake compositor is a temp directory holding `UnixListener`s laid out
//! the way the real compositor lays out its sockets. Each listener runs on
//! its own thread and either plays recorded lines or answers one-shot
//! requests.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use calloop::LoopHandle;
use tempfile::TempDir;

use crate::backend::hyprland::Sockets;
use crate::backend::umbriel;
use crate::core::Effect;
use crate::daemon::Surface;

/// A Popup surface that only records the effects applied to it.
#[derive(Debug, Default)]
pub struct RecordedSurface {
    pub effects: Vec<Effect>,
}

impl Surface for RecordedSurface {
    fn attach<D>(&mut self, _: &LoopHandle<'_, D>) -> std::io::Result<()> {
        Ok(())
    }

    fn apply(&mut self, effect: Effect) {
        self.effects.push(effect);
    }
}

/// Listens on `path`, accepts one client, writes each line followed by
/// `\n`, waits for `wait`, then closes the connection, as a compositor
/// that quits would. Lines are bytes, so a test can play what a
/// compositor really sends, valid UTF-8 or not.
pub fn play_lines(path: &Path, lines: &[impl AsRef<[u8]>], wait: Duration) {
    let listener = bind(path);
    let payload: Vec<u8> = lines
        .iter()
        .flat_map(|line| line.as_ref().iter().copied().chain(*b"\n"))
        .collect();
    thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept event client");
        // The client may already be gone; that is its business.
        let _ = stream.write_all(&payload);
        thread::sleep(wait);
    });
}

/// Every request a fake compositor has received, oldest first.
pub type RequestLog = Arc<Mutex<Vec<String>>>;

/// Listens on `path` and answers one request per connection, the way
/// Hyprland's request socket does: one read, one reply, then close. Each
/// request gets its recorded replies in turn, the last one again once
/// they run out. Requests without a recorded reply get `unknown request`.
/// Returns the log of the requests received; each is logged before it is
/// answered.
pub fn answer_requests(path: &Path, replies: &[(&str, &[&str])]) -> RequestLog {
    let listener = bind(path);
    let replies: HashMap<String, Vec<String>> = replies
        .iter()
        .map(|(request, replies)| {
            let replies = replies.iter().map(|reply| reply.to_string()).collect();
            (request.to_string(), replies)
        })
        .collect();
    let log = RequestLog::default();
    let received = Arc::clone(&log);
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let mut buf = [0; 8192];
            let Ok(n) = stream.read(&mut buf) else {
                continue;
            };
            let request = String::from_utf8_lossy(&buf[..n]).into_owned();
            let mut received = received.lock().unwrap();
            let asked_before = received.iter().filter(|r| **r == request).count();
            let reply = replies
                .get(&request)
                .and_then(|replies| replies.get(asked_before).or(replies.last()));
            received.push(request);
            drop(received);
            let reply = reply.map_or("unknown request", String::as_str);
            let _ = stream.write_all(reply.as_bytes());
        }
    });
    log
}

/// One `j/binds` entry the way Hyprland 0.57 writes it, with an
/// `exec_cmd` dispatcher. An empty `description` means it has none.
pub fn hypr_bind(
    submap: &str,
    universal: bool,
    modmask: u32,
    key: &str,
    keycode: u32,
    description: &str,
) -> String {
    hypr_entry(
        submap,
        universal,
        modmask,
        key,
        keycode,
        description,
        "HL.Dispatcher(exec_cmd)",
    )
}

/// One `j/binds` entry with no modifiers and no description that runs
/// `dispatcher`, such as `HL.Dispatcher(submap)` or a Lua
/// `function: 0x…`.
pub fn hypr_dispatcher_bind(submap: &str, universal: bool, key: &str, dispatcher: &str) -> String {
    hypr_entry(submap, universal, 0, key, 0, "", dispatcher)
}

fn hypr_entry(
    submap: &str,
    universal: bool,
    modmask: u32,
    key: &str,
    keycode: u32,
    description: &str,
    dispatcher: &str,
) -> String {
    format!(
        r#"{{"locked": false, "mouse": false, "release": false, "repeat": false, "longPress": false,
"non_consuming": false, "auto_consuming": false, "has_description": {has_description},
"modmask": {modmask}, "submap": "{submap}", "submap_universal": "{universal}",
"key": "{key}", "keycode": {keycode}, "catch_all": false, "description": "{description}",
"allow_input_capture": false, "dispatcher": "{dispatcher}", "arg": "7"}}"#,
        has_description = !description.is_empty(),
    )
}

/// One `j/monitors` entry, keeping the fields the backend reads among a
/// few it does not.
pub fn hypr_monitor(name: &str, focused: bool) -> String {
    format!(
        r#"{{"id": 0, "name": "{name}", "description": "Some Monitor", "width": 2560,
"height": 1440, "x": 0, "y": 0, "activeWorkspace": {{"id": 1, "name": "1"}},
"scale": 1.25, "focused": {focused}, "dpmsStatus": true}}"#
    )
}

/// A `j/binds` reply holding `entries`.
pub fn binds_json(entries: &[String]) -> String {
    json_array(entries)
}

/// A `j/monitors` reply holding `entries`.
pub fn monitors_json(entries: &[String]) -> String {
    json_array(entries)
}

fn json_array(entries: &[String]) -> String {
    format!("[{}]", entries.join(",\n"))
}

fn bind(path: &Path) -> UnixListener {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    UnixListener::bind(path).unwrap_or_else(|e| panic!("bind {}: {e}", path.display()))
}

/// A fake Umbriel IPC socket in a temp directory. Like Umbriel, it
/// reads one request per connection: it answers the subscription by
/// playing its event lines and closing, and `config-get keybinds` with its
/// recorded reply.
pub struct FakeUmbriel {
    /// Holds the socket; it is removed when the fake is dropped.
    _dir: TempDir,
    socket: PathBuf,
    requests: RequestLog,
}

impl FakeUmbriel {
    /// The reply of an Umbriel with no config file, whose `[keybinds]`
    /// table does not exist.
    pub const NO_KEYBINDS: &str = r#"{"err":"unknown config key: keybinds"}"#;

    /// Starts a compositor with no config file whose socket answers the
    /// subscription with `lines`, then closes.
    pub fn start(lines: &[&str]) -> Self {
        Self::start_with_keybinds(Self::NO_KEYBINDS, lines)
    }

    /// Like [`FakeUmbriel::start`], with `keybinds_reply` as the reply to
    /// `config-get keybinds`.
    pub fn start_with_keybinds(keybinds_reply: &str, lines: &[&str]) -> Self {
        Self::start_reloading(&[keybinds_reply], lines)
    }

    /// Like [`FakeUmbriel::start`], but each `config-get keybinds` is
    /// answered with the next of `keybinds_replies`, the last one again
    /// once they run out, as an Umbriel whose keybinds are edited would.
    pub fn start_reloading(keybinds_replies: &[&str], lines: &[&str]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("umbriel.sock");
        let listener = bind(&socket);
        let events: Vec<u8> = lines
            .iter()
            .flat_map(|line| line.bytes().chain(*b"\n"))
            .collect();
        let keybinds: Arc<Vec<Vec<u8>>> = Arc::new(
            keybinds_replies
                .iter()
                .map(|reply| reply.bytes().chain(*b"\n").collect())
                .collect(),
        );
        let keybinds_asked = Arc::new(Mutex::new(0));
        let requests = RequestLog::default();
        let log = Arc::clone(&requests);
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { return };
                let (events, keybinds, log) =
                    (events.clone(), Arc::clone(&keybinds), Arc::clone(&log));
                let keybinds_asked = Arc::clone(&keybinds_asked);
                thread::spawn(move || {
                    let mut request = String::new();
                    let _ = BufReader::new(&stream).read_line(&mut request);
                    let reply = if request.as_bytes() == umbriel::SUBSCRIBE {
                        events
                    } else if request.as_bytes() == umbriel::CONFIG_GET_KEYBINDS {
                        let mut asked = keybinds_asked.lock().unwrap();
                        let reply = keybinds.get(*asked).or(keybinds.last()).unwrap().clone();
                        *asked += 1;
                        reply
                    } else {
                        b"{\"err\":\"unknown command\"}\n".to_vec()
                    };
                    log.lock().unwrap().push(request);
                    // The client may already be gone; that is its business.
                    let _ = (&stream).write_all(&reply);
                });
            }
        });
        Self {
            _dir: dir,
            socket,
            requests,
        }
    }

    /// The path of the socket.
    pub fn socket(&self) -> PathBuf {
        self.socket.clone()
    }

    /// Every request line the clients wrote, with its newline, in the
    /// order they arrived.
    pub fn received(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }

    /// How many times `request`, a request line with its newline, has
    /// been asked so far.
    pub fn times_asked(&self, request: &[u8]) -> usize {
        self.received()
            .iter()
            .filter(|asked| asked.as_bytes() == request)
            .count()
    }
}

/// A fake Hyprland instance under a temp `XDG_RUNTIME_DIR`.
pub struct FakeHyprland {
    runtime_dir: TempDir,
    requests: RequestLog,
}

impl FakeHyprland {
    pub const SIGNATURE: &str = "fake_1700000000_1";

    /// Starts a compositor with no Binds whose request socket answers
    /// `submap` with `current_submap` and whose event socket plays
    /// `events`, then closes.
    pub fn start(current_submap: &str, events: &[impl AsRef<[u8]>]) -> Self {
        Self::start_with_binds("[]", current_submap, events)
    }

    /// Like [`FakeHyprland::start`], but the event socket stays open for
    /// `open_for` after the last event before it closes.
    pub fn start_open_for(
        open_for: Duration,
        current_submap: &str,
        events: &[impl AsRef<[u8]>],
    ) -> Self {
        Self::start_inner(&["[]"], "[]", &[current_submap], events, open_for)
    }

    /// Like [`FakeHyprland::start`], with `binds_json` as the reply to
    /// `j/binds`.
    pub fn start_with_binds(
        binds_json: &str,
        current_submap: &str,
        events: &[impl AsRef<[u8]>],
    ) -> Self {
        Self::start_inner(
            &[binds_json],
            "[]",
            &[current_submap],
            events,
            Duration::ZERO,
        )
    }

    /// Like [`FakeHyprland::start`] in the default layer, with
    /// `monitors_json` as the reply to `j/monitors`.
    pub fn start_with_monitors(monitors_json: &str, events: &[impl AsRef<[u8]>]) -> Self {
        Self::start_inner(&["[]"], monitors_json, &["default"], events, Duration::ZERO)
    }

    /// Like [`FakeHyprland::start`], but each `j/binds` request is
    /// answered with the next of `binds_replies` and each `submap`
    /// request with the next of `submap_replies`, the last one again once
    /// they run out, as a compositor whose config is reloaded would.
    pub fn start_reloading(
        binds_replies: &[&str],
        submap_replies: &[&str],
        events: &[impl AsRef<[u8]>],
    ) -> Self {
        Self::start_inner(binds_replies, "[]", submap_replies, events, Duration::ZERO)
    }

    /// Starts a compositor answering `j/binds` with `binds_replies` in
    /// turn, `j/monitors` with `monitors_json` and `submap` with
    /// `submap_replies` in turn, whose event socket plays `events` and
    /// stays open for `open_for` before it closes.
    fn start_inner(
        binds_replies: &[&str],
        monitors_json: &str,
        submap_replies: &[&str],
        events: &[impl AsRef<[u8]>],
        open_for: Duration,
    ) -> Self {
        let runtime_dir = tempfile::tempdir().unwrap();
        let instance = Self::instance_dir(runtime_dir.path());
        let requests = answer_requests(
            &instance.join(".socket.sock"),
            &[
                ("submap", submap_replies),
                ("j/binds", binds_replies),
                ("j/monitors", &[monitors_json]),
            ],
        );
        play_lines(&instance.join(".socket2.sock"), events, open_for);
        Self {
            runtime_dir,
            requests,
        }
    }

    /// How many times `request` has been asked so far.
    pub fn times_asked(&self, request: &str) -> usize {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .filter(|asked| *asked == request)
            .count()
    }

    fn instance_dir(runtime_dir: &Path) -> PathBuf {
        runtime_dir.join("hypr").join(Self::SIGNATURE)
    }

    /// The sockets as the backend resolves them from the environment.
    pub fn sockets(&self) -> Sockets {
        Sockets::from_env_vars(|name| match name {
            "XDG_RUNTIME_DIR" => Some(self.runtime_dir.path().as_os_str().to_owned()),
            "HYPRLAND_INSTANCE_SIGNATURE" => Some(Self::SIGNATURE.into()),
            _ => None,
        })
        .expect("fake environment is complete")
    }
}
