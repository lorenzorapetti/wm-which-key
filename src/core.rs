//! The daemon core: a pure state machine that turns backend events into
//! what the Popup should do.

use std::collections::BTreeSet;
use std::time::Duration;

use crate::backend::{BackendEvent, Bind};
use crate::config::{Combo, General, Overrides};
use crate::hint::{self, Group, Model};

/// What the Popup should do in answer to an event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Put the Popup on screen showing `model`, or redraw it with it if it
    /// is already there. It goes on the output with the connector name
    /// `output`; with none, the compositor chooses.
    Show {
        model: Model,
        output: Option<String>,
    },
    /// Take the Popup off screen.
    Hide,
    /// Hand `tick` back to [`Core::tick`] once `after` has passed, to
    /// show the Popup then.
    ScheduleShow { after: Duration, tick: Tick },
}

/// Names one scheduled show, so that a tick for a show that was since
/// cancelled does nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tick(u64);

/// Whether the Popup is on screen, or waiting to be.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Visibility {
    /// Off screen, with no show scheduled.
    #[default]
    Hidden,
    /// Shows when this tick arrives.
    Scheduled(Tick),
    /// On screen.
    Shown,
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
    /// The user's corrections to the Hints.
    overrides: Overrides,
    /// The Overrides already warned about for matching no Bind, by Submap
    /// and key combination, so that each is warned about once.
    unmatched: BTreeSet<(String, Combo)>,
    /// Warnings not yet taken by [`Core::take_warnings`].
    warnings: Vec<String>,
    /// The connector name of the focused output, once the backend says.
    focused_output: Option<String>,
    /// The connector name of the output the Popup is shown on, fixed from
    /// when it comes on screen until it goes.
    shown_on: Option<String>,
    /// Whether the Popup is shown, or scheduled to be.
    visibility: Visibility,
    /// The last tick handed out.
    ticks: u64,
}

impl Core {
    /// A core in the default layer with no Binds yet, following `general`.
    pub fn new(general: General) -> Self {
        Self {
            general,
            ..Self::default()
        }
    }

    /// The same core, with `overrides` applied to its Hints.
    pub fn with_overrides(self, overrides: Overrides) -> Self {
        Self { overrides, ..self }
    }

    /// Takes one backend event and returns the Popup's next step, if the
    /// event changes what it should be doing.
    pub fn handle(&mut self, event: &BackendEvent) -> Option<Effect> {
        match event {
            BackendEvent::SubmapStackChanged(stack) => {
                if *stack == self.stack {
                    return None;
                }
                self.stack = stack.clone();
                if self.stack.is_empty() {
                    let was = std::mem::take(&mut self.visibility);
                    return (was == Visibility::Shown).then_some(Effect::Hide);
                }
                match self.visibility {
                    Visibility::Hidden => Some(self.show_after_delay()),
                    Visibility::Scheduled(_) => None,
                    Visibility::Shown => Some(self.show()),
                }
            }
            BackendEvent::BindsChanged(binds) => {
                self.binds = binds.clone();
                self.warn_of_unmatched_overrides();
                (self.visibility == Visibility::Shown).then(|| self.show())
            }
            // Read at the next show.
            BackendEvent::FocusedOutputChanged(name) => {
                self.focused_output = Some(name.clone());
                None
            }
        }
    }

    /// The warnings since the last call, oldest first: one for each
    /// Override that matches no Bind, the first time it does not.
    pub fn take_warnings(&mut self) -> Vec<String> {
        std::mem::take(&mut self.warnings)
    }

    /// Warns of each Override that matches none of the Binds, unless it
    /// was warned of before.
    fn warn_of_unmatched_overrides(&mut self) {
        for (submap, combo, _) in self.overrides.iter() {
            let matched = self
                .binds
                .iter()
                .any(|bind| bind.submap == submap && bind.combo() == *combo);
            if !matched && self.unmatched.insert((submap.to_owned(), combo.clone())) {
                self.warnings.push(format!(
                    "the Override [submap.{submap}] {combo} matches no Bind"
                ));
            }
        }
    }

    /// Takes back a tick from [`Effect::ScheduleShow`] once its time has
    /// passed, and shows the Popup if that show still stands.
    pub fn tick(&mut self, tick: Tick) -> Option<Effect> {
        (self.visibility == Visibility::Scheduled(tick)).then(|| self.show())
    }

    /// The grouped Hints of the active Submap.
    pub fn groups(&self) -> Vec<Group> {
        hint::groups(&self.stack, &self.binds, &self.overrides, &self.general)
    }

    /// Shows the Popup after the delay, or at once if there is none.
    fn show_after_delay(&mut self) -> Effect {
        if self.general.delay_ms == 0 {
            return self.show();
        }
        self.ticks += 1;
        let tick = Tick(self.ticks);
        self.visibility = Visibility::Scheduled(tick);
        Effect::ScheduleShow {
            after: Duration::from_millis(self.general.delay_ms),
            tick,
        }
    }

    /// Shows the Breadcrumb and the active Submap's Hints: on the focused
    /// output when the Popup comes on screen, and where it already is when
    /// it is redrawn.
    fn show(&mut self) -> Effect {
        if self.visibility != Visibility::Shown {
            self.shown_on = self.focused_output.clone();
        }
        self.visibility = Visibility::Shown;
        Effect::Show {
            model: hint::model(&self.stack, &self.binds, &self.overrides, &self.general),
            output: self.shown_on.clone(),
        }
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
        anywhere(Model {
            breadcrumb: vec![chip(name, true)],
            groups: Vec::new(),
        })
    }

    /// `model` shown where the compositor chooses.
    fn anywhere(model: Model) -> Effect {
        Effect::Show {
            model,
            output: None,
        }
    }

    /// A core that shows the Popup as soon as a Submap is entered.
    fn immediate() -> Core {
        Core::new(General {
            delay_ms: 0,
            ..General::default()
        })
    }

    /// The effects of feeding `events` to a fresh core with no show
    /// delay, in order.
    fn effects(events: &[BackendEvent]) -> Vec<Effect> {
        let mut core = immediate();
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
        anywhere(Model {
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
            [Effect::Show { model, .. }] => model.breadcrumb.clone(),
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
            delay_ms: 0,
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
            matches!(&shown[..], [Effect::Show { model, .. }] if model.groups[0].heading == Heading::Exit),
            "{shown:?}"
        );
    }

    /// The tick of the show `effect` schedules, after checking it waits
    /// `ms`.
    fn scheduled(effect: Option<Effect>, ms: u64) -> Tick {
        match effect {
            Some(Effect::ScheduleShow { after, tick }) => {
                assert_eq!(after, Duration::from_millis(ms));
                tick
            }
            effect => panic!("expected a scheduled show, got {effect:?}"),
        }
    }

    #[test]
    fn entering_a_submap_shows_the_popup_once_the_delay_has_passed() {
        let mut core = Core::new(General::default());

        let tick = scheduled(core.handle(&stack(&["resize"])), 300);

        assert_eq!(core.tick(tick), Some(shown("resize")));
    }

    #[test]
    fn leaving_before_the_delay_cancels_the_show() {
        let mut core = Core::new(General::default());
        let tick = scheduled(core.handle(&stack(&["resize"])), 300);

        assert_eq!(core.handle(&stack(&[])), None);
        assert_eq!(core.tick(tick), None);
    }

    #[test]
    fn entering_again_after_leaving_early_waits_the_whole_delay_again() {
        let mut core = Core::new(General::default());
        let abandoned = scheduled(core.handle(&stack(&["resize"])), 300);
        core.handle(&stack(&[]));

        let entered = scheduled(core.handle(&stack(&["layout"])), 300);

        assert_eq!(core.tick(abandoned), None);
        assert_eq!(core.tick(entered), Some(shown("layout")));
    }

    #[test]
    fn a_delay_of_zero_shows_the_popup_at_once() {
        let mut core = Core::new(General {
            delay_ms: 0,
            ..General::default()
        });

        assert_eq!(core.handle(&stack(&["resize"])), Some(shown("resize")));
    }

    #[test]
    fn switching_submaps_while_shown_redraws_without_a_new_delay() {
        let mut core = Core::new(General::default());
        let tick = scheduled(core.handle(&stack(&["resize"])), 300);
        core.tick(tick);

        assert_eq!(core.handle(&stack(&["layout"])), Some(shown("layout")));
    }

    #[test]
    fn switching_submaps_before_the_delay_keeps_the_first_deadline() {
        let mut core = Core::new(General::default());
        let tick = scheduled(core.handle(&stack(&["resize"])), 300);

        assert_eq!(core.handle(&stack(&["layout"])), None);
        assert_eq!(core.tick(tick), Some(shown("layout")));
    }

    #[test]
    fn a_change_of_binds_before_the_delay_does_not_show_the_popup() {
        let mut core = Core::new(General::default());
        scheduled(core.handle(&stack(&["resize"])), 300);

        assert_eq!(core.handle(&BackendEvent::BindsChanged(Vec::new())), None);
    }

    /// A core with no show delay following the Overrides in `toml`.
    fn overridden(toml: &str) -> Core {
        let overrides = crate::config::parse(toml)
            .expect("valid Overrides")
            .overrides;
        immediate().with_overrides(overrides)
    }

    #[test]
    fn an_override_relabels_the_hint_of_its_bind() {
        let mut core = overridden("[submap.resize]\n\"super+left\" = { label = \"Shrink\" }\n");
        core.handle(&BackendEvent::BindsChanged(vec![
            bind("resize", "LEFT", Some("Resize Left")),
            bind("layout", "LEFT", Some("Move Left")),
        ]));

        assert_eq!(
            core.handle(&stack(&["resize"])),
            Some(actions("resize", &[hint("Shrink", &["◆", "LEFT"])]))
        );
        assert_eq!(
            core.handle(&stack(&["layout"])),
            Some(actions("layout", &[hint("Move Left", &["◆", "LEFT"])]))
        );
    }

    #[test]
    fn an_override_hides_the_hint_of_its_bind() {
        let mut core = overridden("[submap.resize]\n\"SUPER+X\" = { hide = true }\n");
        core.handle(&BackendEvent::BindsChanged(vec![
            bind("resize", "x", Some("Close")),
            bind("resize", "LEFT", Some("Left")),
        ]));

        assert_eq!(
            core.handle(&stack(&["resize"])),
            Some(actions("resize", &[hint("Left", &["◆", "LEFT"])]))
        );
    }

    #[test]
    fn an_override_that_matches_no_bind_warns_once() {
        let mut core = overridden(
            "[submap.resize]\n\
             \"SUPER+LEFT\" = { label = \"Shrink\" }\n\
             \"SUPER+Z\" = { hide = true }\n\
             [submap.gone]\n\
             \"SUPER+LEFT\" = { hide = true }\n",
        );
        let binds = BackendEvent::BindsChanged(vec![bind("resize", "LEFT", None)]);

        core.handle(&binds);
        let first = core.take_warnings();
        core.handle(&binds);

        assert_eq!(
            first,
            [
                "the Override [submap.gone] SUPER+LEFT matches no Bind",
                "the Override [submap.resize] SUPER+Z matches no Bind",
            ]
        );
        assert_eq!(core.take_warnings(), [] as [String; 0]);
    }

    /// The headings of the Popup's groups, each with its labels.
    fn headings(effect: Option<Effect>) -> Vec<(Heading, Vec<String>)> {
        let Some(Effect::Show { model, .. }) = effect else {
            panic!("expected the Popup shown, got {effect:?}");
        };
        model
            .groups
            .into_iter()
            .map(|group| {
                let labels = group.hints.into_iter().map(|hint| hint.label).collect();
                (group.heading, labels)
            })
            .collect()
    }

    #[test]
    fn an_override_of_kind_exit_moves_its_hint_to_the_exit_group() {
        let mut core = overridden("[submap.resize]\n\"SUPER+Q\" = { kind = \"exit\" }\n");
        core.handle(&BackendEvent::BindsChanged(vec![
            bind("resize", "Q", Some("Quit")),
            bind("resize", "L", Some("Grow")),
        ]));

        assert_eq!(
            headings(core.handle(&stack(&["resize"]))),
            [
                (Heading::Actions, vec!["Grow".to_owned()]),
                (Heading::Exit, vec!["Quit".to_owned()]),
            ]
        );
    }

    #[test]
    fn an_override_of_kind_action_demotes_a_hyprland_exit_to_the_actions() {
        let mut core = overridden("[submap.resize]\n\"SUPER+M\" = { kind = \"action\" }\n");
        core.handle(&BackendEvent::BindsChanged(vec![Bind {
            action: "HL.Dispatcher(submap)".into(),
            kind: Kind::ExitsSubmap,
            ..bind("resize", "M", Some("Move"))
        }]));

        assert_eq!(
            headings(core.handle(&stack(&["resize"]))),
            [(Heading::Actions, vec!["Move".to_owned()])]
        );
    }

    #[test]
    fn an_override_that_enters_a_submap_moves_its_hint_to_the_submaps_group() {
        let mut core = overridden("[submap.resize]\n\"SUPER+M\" = { enters = \"move\" }\n");
        core.handle(&BackendEvent::BindsChanged(vec![
            bind("resize", "M", Some("Move")),
            bind("resize", "L", Some("Grow")),
        ]));

        // The renderer marks every Hint of the Submaps group with ▸.
        assert_eq!(
            headings(core.handle(&stack(&["resize"]))),
            [
                (Heading::Submaps, vec!["Move".to_owned()]),
                (Heading::Actions, vec!["Grow".to_owned()]),
            ]
        );
    }

    #[test]
    fn overrides_are_not_checked_before_the_binds_arrive() {
        let mut core = overridden("[submap.resize]\n\"SUPER+Z\" = { hide = true }\n");

        core.handle(&stack(&["resize"]));

        assert_eq!(core.take_warnings(), [] as [String; 0]);
    }

    fn focused(name: &str) -> BackendEvent {
        BackendEvent::FocusedOutputChanged(name.into())
    }

    /// The output the Popup is shown on by `effect`.
    fn output_of(effect: &Effect) -> Option<&str> {
        match effect {
            Effect::Show { output, .. } => output.as_deref(),
            effect => panic!("expected the Popup shown, got {effect:?}"),
        }
    }

    #[test]
    fn the_popup_opens_on_the_focused_output() {
        let shown = effects(&[focused("DP-1"), stack(&["resize"])]);

        assert_eq!(
            shown.iter().map(output_of).collect::<Vec<_>>(),
            [Some("DP-1")]
        );
    }

    #[test]
    fn focus_moving_while_hidden_opens_the_next_popup_there() {
        let shown = effects(&[
            focused("DP-1"),
            stack(&["resize"]),
            stack(&[]),
            focused("HDMI-A-1"),
            stack(&["resize"]),
        ]);

        assert_eq!(output_of(&shown[2]), Some("HDMI-A-1"));
    }

    #[test]
    fn a_shown_popup_stays_on_its_output_when_focus_moves() {
        let shown = effects(&[
            focused("DP-1"),
            stack(&["resize"]),
            focused("HDMI-A-1"),
            stack(&["layout"]),
        ]);

        assert_eq!(output_of(&shown[1]), Some("DP-1"));
    }

    #[test]
    fn with_no_focused_output_the_compositor_chooses() {
        let shown = effects(&[stack(&["resize"])]);

        assert_eq!(output_of(&shown[0]), None);
    }

    #[test]
    fn a_change_of_focus_alone_does_nothing() {
        assert_eq!(effects(&[focused("DP-1"), focused("HDMI-A-1")]), []);
    }

    #[test]
    fn a_change_of_binds_does_not_show_the_popup() {
        assert_eq!(effects(&[BackendEvent::BindsChanged(Vec::new())]), []);
    }
}
