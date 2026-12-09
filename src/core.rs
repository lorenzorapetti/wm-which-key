//! The daemon core: a pure state machine that turns backend events into
//! what the Popup should do.

use crate::backend::{BackendEvent, Bind};
use crate::config::General;
use crate::hint::{self, Group, Model};

/// What the Popup should do in answer to an event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Put the Popup on screen showing this model, or redraw it with it if
    /// it is already there.
    Show(Model),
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
    /// The `[general]` settings the Popup model follows.
    general: General,
}

impl Core {
    /// A core in the default layer with no Binds yet, following `general`.
    pub fn new(general: General) -> Self {
        Self {
            general,
            ..Self::default()
        }
    }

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
        hint::groups(&self.stack, &self.binds, &self.general)
    }

    /// An empty stack is the default layer, which has no Popup.
    fn shown(&self) -> bool {
        !self.stack.is_empty()
    }

    /// Shows the Breadcrumb and the active Submap's Hints.
    fn show(&self) -> Effect {
        Effect::Show(hint::model(&self.stack, &self.binds, &self.general))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::{Bind, Kind, Modifier};
    use crate::config::General;
    use crate::hint::{Chip, Heading, Hint};

    fn stack(names: &[&str]) -> BackendEvent {
        BackendEvent::SubmapStackChanged(names.iter().map(|name| name.to_string()).collect())
    }

    /// The Popup shown in the single Submap `name`, with no Hints.
    fn shown(name: &str) -> Effect {
        Effect::Show(Model {
            breadcrumb: vec![chip(name, true)],
            groups: Vec::new(),
        })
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
        assert_eq!(
            effects(&[stack(&[]), stack(&["resize"])]),
            [shown("resize")]
        );
    }

    #[test]
    fn leaving_the_submap_hides_the_popup() {
        assert_eq!(
            effects(&[stack(&["resize"]), stack(&[])]),
            [shown("resize"), Effect::Hide]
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
            [shown("resize"), Effect::Hide]
        );
    }

    #[test]
    fn switching_between_submaps_redraws_the_popup() {
        assert_eq!(
            effects(&[stack(&["resize"]), stack(&["layout"])]),
            [shown("resize"), shown("layout")]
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

    /// The Popup shown in the single Submap `name` with `hints` as its
    /// only group, under Actions.
    fn actions(name: &str, hints: &[Hint]) -> Effect {
        Effect::Show(Model {
            breadcrumb: vec![chip(name, true)],
            groups: vec![Group {
                heading: Heading::Actions,
                hints: hints.to_vec(),
            }],
        })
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
            [actions(
                "resize",
                &[
                    hint("exec_cmd", &["◆", "X"]),
                    hint("Resize Left", &["◆", "LEFT"]),
                ]
            )]
        );
    }

    #[test]
    fn a_change_of_binds_while_shown_redraws_the_popup() {
        let binds = BackendEvent::BindsChanged(vec![bind("resize", "LEFT", Some("Left"))]);

        assert_eq!(
            effects(&[stack(&["resize"]), binds]),
            [
                shown("resize"),
                actions("resize", &[hint("Left", &["◆", "LEFT"])])
            ]
        );
    }

    fn chip(name: &str, active: bool) -> Chip {
        Chip {
            name: name.into(),
            active,
        }
    }

    /// The Breadcrumb the Popup shows on entering `names`.
    fn breadcrumb(names: &[&str]) -> Vec<Chip> {
        match effects(&[stack(names)]).as_slice() {
            [Effect::Show(model)] => model.breadcrumb.clone(),
            effects => panic!("expected one Show, got {effects:?}"),
        }
    }

    #[test]
    fn a_stack_of_one_gives_one_active_chip() {
        assert_eq!(breadcrumb(&["resize"]), [chip("resize", true)]);
    }

    #[test]
    fn a_stack_of_three_gives_two_dim_chips_then_the_active_one() {
        assert_eq!(
            breadcrumb(&["launch", "browser", "profile"]),
            [
                chip("launch", false),
                chip("browser", false),
                chip("profile", true),
            ]
        );
    }

    #[test]
    fn hiding_exits_leaves_out_the_exit_group() {
        let general = General {
            show_exits: false,
            ..General::default()
        };
        let mut core = Core::new(general);
        let binds = BackendEvent::BindsChanged(vec![
            Bind {
                kind: Kind::ExitsSubmap,
                ..bind("resize", "ESCAPE", Some("Leave"))
            },
            bind("resize", "LEFT", Some("Left")),
        ]);

        core.handle(&binds);
        let effect = core.handle(&stack(&["resize"]));

        assert_eq!(
            effect,
            Some(actions("resize", &[hint("Left", &["◆", "LEFT"])]))
        );
    }

    #[test]
    fn exits_are_shown_by_default() {
        let binds = BackendEvent::BindsChanged(vec![Bind {
            kind: Kind::ExitsSubmap,
            ..bind("resize", "ESCAPE", Some("Leave"))
        }]);

        let shown = effects(&[binds, stack(&["resize"])]);

        assert!(
            matches!(&shown[..], [Effect::Show(model)] if model.groups[0].heading == Heading::Exit),
            "{shown:?}"
        );
    }

    #[test]
    fn a_change_of_binds_does_not_show_the_popup() {
        assert_eq!(effects(&[BackendEvent::BindsChanged(Vec::new())]), []);
    }
}
