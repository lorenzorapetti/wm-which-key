//! The Hint model: what the Popup lists for the active Submap.

use crate::backend::Bind;

/// One entry in the Popup, for one Bind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hint {
    /// What the Bind does: the user's description, or else the
    /// compositor's own text for the action.
    pub label: String,
    /// The key combination in config notation, such as `SUPER+SHIFT+Q`.
    pub keys: String,
}

/// The Hints of the active Submap, the last of `stack`, in the order of
/// `binds`. The default layer, an empty stack, has none.
pub fn hints(stack: &[String], binds: &[Bind]) -> Vec<Hint> {
    let Some(active) = stack.last() else {
        return Vec::new();
    };
    binds
        .iter()
        .filter(|bind| &bind.submap == active)
        .map(|bind| Hint {
            label: bind
                .description
                .clone()
                .unwrap_or_else(|| bind.action.clone()),
            keys: combination(bind),
        })
        .collect()
}

/// The Bind's key combination in config notation, such as `SUPER+SHIFT+Q`.
fn combination(bind: &Bind) -> String {
    bind.modifiers
        .iter()
        .map(|modifier| modifier.name())
        .chain([bind.key.as_str()])
        .collect::<Vec<_>>()
        .join("+")
}
