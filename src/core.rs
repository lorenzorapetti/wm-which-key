//! The daemon core: a pure state machine that turns backend events into
//! what the Popup should do.

use crate::backend::BackendEvent;

/// What the Popup should do in answer to an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    /// Put the Popup on screen.
    Show,
    /// Take the Popup off screen.
    Hide,
}

/// Tracks whether the Popup is shown.
#[derive(Debug, Default)]
pub struct Core {
    shown: bool,
}

impl Core {
    /// Takes one backend event and returns the Popup's next step, if the
    /// event changes what it should be doing.
    pub fn handle(&mut self, event: &BackendEvent) -> Option<Effect> {
        let BackendEvent::SubmapStackChanged(stack) = event else {
            return None;
        };
        // An empty stack is the default layer, which has no Popup.
        let shown = !stack.is_empty();
        if shown == self.shown {
            return None;
        }
        self.shown = shown;
        Some(if shown { Effect::Show } else { Effect::Hide })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stack(names: &[&str]) -> BackendEvent {
        BackendEvent::SubmapStackChanged(names.iter().map(|name| name.to_string()).collect())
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
        assert_eq!(effects(&[stack(&[]), stack(&["resize"])]), [Effect::Show]);
    }

    #[test]
    fn leaving_the_submap_hides_the_popup() {
        assert_eq!(
            effects(&[stack(&["resize"]), stack(&[])]),
            [Effect::Show, Effect::Hide]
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
            [Effect::Show, Effect::Hide]
        );
    }

    #[test]
    fn switching_between_submaps_keeps_the_popup_shown() {
        assert_eq!(
            effects(&[stack(&["resize"]), stack(&["layout"])]),
            [Effect::Show]
        );
    }

    #[test]
    fn a_change_of_binds_does_not_show_the_popup() {
        assert_eq!(effects(&[BackendEvent::BindsChanged(Vec::new())]), []);
    }
}
