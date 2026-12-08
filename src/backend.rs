//! Compositor backends. Each one owns the compositor's sockets on its own
//! thread and pushes standardised events to the main loop.

pub mod hyprland;

/// What a backend reports. Each event carries the full current state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackendEvent {
    /// The Submap stack, outermost first. Empty means the default layer.
    SubmapStackChanged(Vec<String>),
}
