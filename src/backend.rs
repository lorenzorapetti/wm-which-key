//! Compositor backends. Each one owns the compositor's sockets on its own
//! thread and pushes standardised events to the main loop.

pub mod hyprland;

/// What a backend reports. Each event carries the full current state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackendEvent {
    /// The Submap stack, outermost first. Empty means the default layer.
    SubmapStackChanged(Vec<String>),
    /// Every effective Bind: a Bind active in several Submaps appears once
    /// for each of them.
    BindsChanged(Vec<Bind>),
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

/// What a Bind does to the Submap stack, which decides its Hint's group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// Enters another Submap.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "Hyprland cannot tell; the Umbriel backend can")
    )]
    EntersSubmap,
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

impl Modifier {
    /// The modifier's name in key-combination notation, as in
    /// `SUPER+SHIFT+Q`.
    pub fn name(self) -> &'static str {
        match self {
            Modifier::Super => "SUPER",
            Modifier::Shift => "SHIFT",
            Modifier::Ctrl => "CTRL",
            Modifier::Alt => "ALT",
        }
    }
}
