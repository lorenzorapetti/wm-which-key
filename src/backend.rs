//! Compositor backends. Each one owns the compositor's sockets on its own
//! thread and pushes standardised events to the main loop.

pub mod hyprland;
pub mod umbriel;

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::thread::JoinHandle;

use calloop::channel::Sender;

use crate::config::{Backend, Combo};

/// How to reach the compositor the daemon follows.
#[derive(Debug, Clone)]
pub enum Connection {
    /// The sockets of one Hyprland instance.
    Hyprland(hyprland::Sockets),
    /// The path of Umbriel's IPC socket.
    Umbriel(PathBuf),
}

impl Connection {
    /// Connects to the compositor and starts its backend thread, which
    /// sends events on `tx` until the compositor's socket closes.
    pub fn spawn(self, tx: Sender<BackendEvent>) -> io::Result<JoinHandle<()>> {
        match self {
            Connection::Hyprland(sockets) => hyprland::spawn(sockets, tx),
            Connection::Umbriel(socket) => umbriel::spawn(socket, tx),
        }
    }
}

/// No supported compositor was found in the environment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoCompositor;

impl std::fmt::Display for NoCompositor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(
            "no supported compositor found: HYPRLAND_INSTANCE_SIGNATURE (Hyprland) and \
             UMBRIEL_SOCKET (Umbriel) are unset, and there is no \
             $XDG_RUNTIME_DIR/umbriel-$WAYLAND_DISPLAY.sock",
        )
    }
}

impl std::error::Error for NoCompositor {}

/// The backend to talk to: `forced` when the user set one, else the
/// compositor the environment, read by `var`, points at.
/// `socket_exists` says whether a socket is at a path. A variable set
/// to the empty string counts as unset. Hyprland wins when both are found.
pub fn detect(
    forced: Option<Backend>,
    var: impl Fn(&str) -> Option<OsString>,
    socket_exists: impl Fn(&Path) -> bool,
) -> Result<Backend, NoCompositor> {
    let var = |name: &str| var(name).filter(|value| !value.is_empty());
    if let Some(backend) = forced {
        return Ok(backend);
    }
    if var("HYPRLAND_INSTANCE_SIGNATURE").is_some() {
        return Ok(Backend::Hyprland);
    }
    if var("UMBRIEL_SOCKET").is_some() {
        return Ok(Backend::Umbriel);
    }
    match umbriel::socket_path(var) {
        Some(socket) if socket_exists(&socket) => Ok(Backend::Umbriel),
        _ => Err(NoCompositor),
    }
}

/// What a backend reports. Each event carries the full current state.
#[allow(
    clippy::enum_variant_names,
    reason = "each event names the state that changed, as the spec does"
)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackendEvent {
    /// The Submap stack, outermost first. Empty means the default layer.
    SubmapStackChanged(Vec<String>),
    /// Every effective Bind: a Bind active in several Submaps appears once
    /// for each of them.
    BindsChanged(Vec<Bind>),
    /// The connector name of the output that has focus, such as `DP-1`.
    FocusedOutputChanged(String),
}

/// A key combination the compositor maps to an action, standardised across
/// backends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bind {
    /// The Submap the Bind is active in. Empty means the default layer.
    pub submap: String,
    /// The held modifiers, in keycap order.
    pub modifiers: Vec<Modifier>,
    /// The key as the compositor names it.
    pub key: String,
    /// The user's own text for the Bind, if they wrote one.
    pub description: Option<String>,
    /// The compositor's own text for the action, unparsed.
    pub action: String,
    /// What the Bind does to the Submap stack.
    pub kind: Kind,
}

impl Bind {
    /// The Bind's key combination in the normal form Overrides are
    /// written in.
    pub fn combo(&self) -> Combo {
        Combo::new(self.modifiers.iter().copied(), &self.key)
    }
}

/// What a Bind does to the Submap stack, which decides its Hint's group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// Enters the Submap it names. Hyprland cannot tell; an Override can.
    EntersSubmap(String),
    /// Leaves the active Submap.
    ExitsSubmap,
    /// Anything else.
    Action,
}

/// A modifier key. The order is the order keycaps are drawn in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Modifier {
    Super,
    Shift,
    Ctrl,
    Alt,
}

#[cfg(test)]
mod tests {
    use super::*;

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

    /// A filesystem with no files.
    fn nothing(_: &Path) -> bool {
        false
    }

    #[test]
    fn a_hyprland_instance_signature_means_hyprland() {
        let var = env(&[
            ("HYPRLAND_INSTANCE_SIGNATURE", "abc"),
            ("XDG_RUNTIME_DIR", "/run/user/1000"),
        ]);

        assert_eq!(detect(None, var, nothing), Ok(Backend::Hyprland));
    }

    #[test]
    fn an_umbriel_socket_variable_means_umbriel() {
        let var = env(&[("UMBRIEL_SOCKET", "/tmp/umbriel.sock")]);

        assert_eq!(detect(None, var, nothing), Ok(Backend::Umbriel));
    }

    #[test]
    fn an_umbriel_socket_for_the_wayland_display_means_umbriel() {
        let var = env(&[
            ("XDG_RUNTIME_DIR", "/run/user/1000"),
            ("WAYLAND_DISPLAY", "wayland-1"),
        ]);
        let socket = |path: &Path| path == Path::new("/run/user/1000/umbriel-wayland-1.sock");

        assert_eq!(detect(None, var, socket), Ok(Backend::Umbriel));
    }

    #[test]
    fn an_umbriel_socket_for_another_wayland_display_is_not_umbriel() {
        let var = env(&[
            ("XDG_RUNTIME_DIR", "/run/user/1000"),
            ("WAYLAND_DISPLAY", "wayland-0"),
        ]);
        let socket = |path: &Path| path == Path::new("/run/user/1000/umbriel-wayland-1.sock");

        assert_eq!(detect(None, var, socket), Err(NoCompositor));
    }

    #[test]
    fn a_forced_backend_overrides_detection() {
        let hyprland = env(&[("HYPRLAND_INSTANCE_SIGNATURE", "abc")]);

        assert_eq!(
            detect(Some(Backend::Umbriel), hyprland, nothing),
            Ok(Backend::Umbriel)
        );
        assert_eq!(
            detect(Some(Backend::Hyprland), env(&[]), nothing),
            Ok(Backend::Hyprland)
        );
    }

    #[test]
    fn an_empty_variable_counts_as_unset() {
        let var = env(&[("HYPRLAND_INSTANCE_SIGNATURE", ""), ("UMBRIEL_SOCKET", "")]);

        assert_eq!(detect(None, var, nothing), Err(NoCompositor));
    }

    #[test]
    fn no_compositor_names_both_variables() {
        let error = detect(None, env(&[("XDG_RUNTIME_DIR", "/run/user/1000")]), nothing)
            .unwrap_err()
            .to_string();

        assert!(error.contains("HYPRLAND_INSTANCE_SIGNATURE"), "{error}");
        assert!(error.contains("UMBRIEL_SOCKET"), "{error}");
    }
}
