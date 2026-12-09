//! The daemon core: a pure state machine that turns backend events into
//! what the Popup should do.

use crate::backend::{BackendEvent, Bind};
use crate::hint::{self, Group};

/// What the Popup should do in answer to an event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Put the Popup on screen listing these groups of Hints, or redraw it
    /// with them if it is already there.
    Show(Vec<Group>),
    /// Take the Popup off screen.
    Hide,
}

/// Tracks the Submap stack and the Binds, and whether the Popup is shown.
#[derive(Debug, Default)]
pub struct Core {
    /// The Submap stack, outermost first. Empty means the default layer.
    stack: Vec<String>,
    /// The latest effective Binds of every Submap.
    binds: Vec<Bind>,
}

impl Core {
    /// Takes one backend event and returns the Popup's next step, if the
    /// event changes what it should be doing.
    pub fn handle(&mut self, event: &BackendEvent) -> Option<Effect> {
        match event {
            BackendEvent::SubmapStackChanged(stack) => {
                if *stack == self.stack {
                    return None;
                }
                let was_shown = self.shown();
                self.stack = stack.clone();
                if self.shown() {
                    Some(self.show())
                } else {
                    was_shown.then_some(Effect::Hide)
                }
            }
            BackendEvent::BindsChanged(binds) => {
                self.binds = binds.clone();
                self.shown().then(|| self.show())
            }
        }
    }

    /// The grouped Hints of the active Submap.
    pub fn groups(&self) -> Vec<Group> {
        hint::groups(&self.stack, &self.binds)
    }

    /// An empty stack is the default layer, which has no Popup.
    fn shown(&self) -> bool {
        !self.stack.is_empty()
    }

    /// Shows the active Submap's Hints.
    fn show(&self) -> Effect {
        Effect::Show(self.groups())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::{Bind, Kind, Modifier};
    use crate::hint::{Heading, Hint};

    fn stack(names: &[&str]) -> BackendEvent {
        BackendEvent::SubmapStackChanged(names.iter().map(|name| name.to_string()).collect())
    }

    /// The Popup shown with no Hints.
    fn shown() -> Effect {
        Effect::Show(Vec::new())
    }

    /// The effects of feeding `events` to a fresh core, in order.
    fn effects(events: &[BackendEvent]) -> Vec<Effect> {
        let mut core = Core::default();
        events
            .iter()
            .filter_map(|event| core.handle(event))
            .collect()
    }

    #[test]
    fn the_default_layer_shows_nothing() {
        assert_eq!(effects(&[stack(&[])]), []);
    }

    #[test]
    fn entering_a_submap_shows_the_popup() {
        assert_eq!(effects(&[stack(&[]), stack(&["resize"])]), [shown()]);
    }

    #[test]
    fn leaving_the_submap_hides_the_popup() {
        assert_eq!(
            effects(&[stack(&["resize"]), stack(&[])]),
            [shown(), Effect::Hide]
        );
    }

    #[test]
    fn a_repeated_state_does_nothing() {
        assert_eq!(
            effects(&[
                stack(&["resize"]),
                stack(&["resize"]),
                stack(&[]),
                stack(&[]),
            ]),
            [shown(), Effect::Hide]
        );
    }

    #[test]
    fn switching_between_submaps_redraws_the_popup() {
        assert_eq!(
            effects(&[stack(&["resize"]), stack(&["layout"])]),
            [shown(), shown()]
        );
    }

    fn bind(submap: &str, key: &str, description: Option<&str>) -> Bind {
        Bind {
            submap: submap.into(),
            modifiers: vec![Modifier::Super],
            key: key.into(),
            description: description.map(Into::into),
            action: "HL.Dispatcher(exec_cmd)".into(),
            kind: Kind::Action,
        }
    }

    fn hint(label: &str, keys: &[&str]) -> Hint {
        Hint {
            label: label.into(),
            keys: keys.iter().map(|&key| key.into()).collect(),
        }
    }

    /// The Popup shown with `hints` as its only group, under Actions.
    fn actions(hints: &[Hint]) -> Effect {
        Effect::Show(vec![Group {
            heading: Heading::Actions,
            hints: hints.to_vec(),
        }])
    }

    #[test]
    fn entering_a_submap_shows_exactly_its_binds() {
        let binds = BackendEvent::BindsChanged(vec![
            bind("", "RETURN", Some("Terminal")),
            bind("resize", "LEFT", Some("Resize Left")),
            bind("layout", "H", Some("Horizontal")),
            bind("resize", "X", None),
        ]);

        assert_eq!(
            effects(&[binds, stack(&["resize"])]),
            [actions(&[
                hint("exec_cmd", &["◆", "X"]),
                hint("Resize Left", &["◆", "LEFT"]),
            ])]
        );
    }

    #[test]
    fn a_change_of_binds_while_shown_redraws_the_popup() {
        let binds = BackendEvent::BindsChanged(vec![bind("resize", "LEFT", Some("Left"))]);

        assert_eq!(
            effects(&[stack(&["resize"]), binds]),
            [shown(), actions(&[hint("Left", &["◆", "LEFT"])])]
        );
    }

    #[test]
    fn a_change_of_binds_does_not_show_the_popup() {
        assert_eq!(effects(&[BackendEvent::BindsChanged(Vec::new())]), []);
    }
}
