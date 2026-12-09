//! The Hint model: what the Popup lists for the active Submap.

use crate::backend::{Bind, Kind};

/// The heading of a group of Hints. The order is the order the groups are
/// listed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Heading {
    /// Hints that enter another Submap.
    Submaps,
    /// Hints that act without changing the Submap.
    Actions,
    /// Hints that leave the active Submap.
    Exit,
}

impl Heading {
    /// Every heading, in listing order.
    const ALL: [Heading; 3] = [Heading::Submaps, Heading::Actions, Heading::Exit];

    /// The heading's text.
    pub fn text(self) -> &'static str {
        match self {
            Heading::Submaps => "Submaps",
            Heading::Actions => "Actions",
            Heading::Exit => "Exit",
        }
    }

    /// The group a Bind of `kind` is listed under.
    fn of(kind: &Kind) -> Self {
        match kind {
            Kind::EntersSubmap => Heading::Submaps,
            Kind::Action => Heading::Actions,
            Kind::ExitsSubmap => Heading::Exit,
        }
    }
}

/// The Hints listed under one heading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    /// What the Hints have in common.
    pub heading: Heading,
    /// Never empty.
    pub hints: Vec<Hint>,
}

/// One entry in the Popup, for one Bind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hint {
    /// What the Bind does: the user's description, or else a name made
    /// from the compositor's own text for the action.
    pub label: String,
    /// The key combination in config notation, such as `SUPER+SHIFT+Q`.
    pub keys: String,
}

/// The Hints of the active Submap, the last of `stack`, grouped by heading
/// in listing order. Empty groups are left out, and the default layer, an
/// empty stack, has none.
pub fn groups(stack: &[String], binds: &[Bind]) -> Vec<Group> {
    let Some(active) = stack.last() else {
        return Vec::new();
    };
    let mut binds: Vec<&Bind> = binds.iter().filter(|bind| &bind.submap == active).collect();
    binds.sort_by_cached_key(|bind| sort_key(bind));
    Heading::ALL
        .into_iter()
        .filter_map(|heading| {
            let hints: Vec<Hint> = binds
                .iter()
                .filter(|bind| Heading::of(&bind.kind) == heading)
                .map(|bind| hint(bind))
                .collect();
            (!hints.is_empty()).then_some(Group { heading, hints })
        })
        .collect()
}

/// Where a Bind's Hint goes within its group: single-character keys by
/// lower-cased character, then named keys, then fewer modifiers first.
fn sort_key(bind: &Bind) -> (bool, String, usize) {
    let mut chars = bind.key.chars();
    let (named, key) = match (chars.next(), chars.next()) {
        (Some(c), None) => (false, c.to_lowercase().collect()),
        _ => (true, bind.key.clone()),
    };
    (named, key, bind.modifiers.len())
}

fn hint(bind: &Bind) -> Hint {
    Hint {
        label: label(bind),
        keys: combination(bind),
    }
}

/// The Bind's description; else its Hyprland dispatcher's name, `resize`
/// for `HL.Dispatcher(resize)`; else "Lua function" for a Lua
/// `function: 0x…`; else the action text as it is. Every Bind gets a
/// label, so none is hidden for lack of one.
fn label(bind: &Bind) -> String {
    if let Some(description) = &bind.description {
        return description.clone();
    }
    if let Some(dispatcher) = bind
        .action
        .strip_prefix("HL.Dispatcher(")
        .and_then(|rest| rest.strip_suffix(')'))
    {
        return dispatcher.to_owned();
    }
    if bind.action.starts_with("function: ") {
        return "Lua function".to_owned();
    }
    bind.action.clone()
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::Modifier;

    fn stack(active: &str) -> Vec<String> {
        vec![active.to_owned()]
    }

    /// A Bind in the `resize` Submap with a description.
    fn bind(modifiers: &[Modifier], key: &str, label: &str, kind: Kind) -> Bind {
        Bind {
            submap: "resize".into(),
            modifiers: modifiers.to_vec(),
            key: key.into(),
            description: Some(label.into()),
            action: "HL.Dispatcher(exec_cmd)".into(),
            kind,
        }
    }

    fn action(key: &str, label: &str) -> Bind {
        bind(&[], key, label, Kind::Action)
    }

    /// The headings and labels of the Popup for the `resize` Submap.
    fn listed(binds: &[Bind]) -> Vec<(Heading, Vec<String>)> {
        groups(&stack("resize"), binds)
            .into_iter()
            .map(|group| {
                let labels = group.hints.into_iter().map(|hint| hint.label).collect();
                (group.heading, labels)
            })
            .collect()
    }

    fn group(heading: Heading, labels: &[&str]) -> (Heading, Vec<String>) {
        (
            heading,
            labels.iter().map(|label| label.to_string()).collect(),
        )
    }

    #[test]
    fn hints_are_grouped_under_submaps_actions_and_exit_in_that_order() {
        let binds = [
            bind(&[], "ESCAPE", "Leave", Kind::ExitsSubmap),
            action("L", "Grow"),
            bind(&[], "M", "Move", Kind::EntersSubmap),
        ];

        assert_eq!(
            listed(&binds),
            [
                group(Heading::Submaps, &["Move"]),
                group(Heading::Actions, &["Grow"]),
                group(Heading::Exit, &["Leave"]),
            ]
        );
    }

    #[test]
    fn empty_groups_are_left_out() {
        let binds = [
            action("L", "Grow"),
            bind(&[], "ESCAPE", "Leave", Kind::ExitsSubmap),
        ];

        assert_eq!(
            listed(&binds),
            [
                group(Heading::Actions, &["Grow"]),
                group(Heading::Exit, &["Leave"]),
            ]
        );
    }

    #[test]
    fn only_the_active_submap_is_listed() {
        let other = Bind {
            submap: "layout".into(),
            ..action("H", "Horizontal")
        };

        assert_eq!(
            listed(&[other, action("L", "Grow")]),
            [group(Heading::Actions, &["Grow"])]
        );
    }

    #[test]
    fn hints_sort_by_character_then_named_keys_then_fewer_modifiers() {
        use Modifier::*;
        let binds = [
            action("RETURN", "Return"),
            bind(&[Super, Shift], "b", "Shift b", Kind::Action),
            action("LEFT", "Left"),
            bind(&[Super], "LEFT", "Super Left", Kind::Action),
            action("B", "b"),
            action("a", "a"),
            action("ESCAPE", "Escape"),
        ];

        assert_eq!(
            listed(&binds),
            [group(
                Heading::Actions,
                &[
                    "a",
                    "b",
                    "Shift b",
                    "Escape",
                    "Left",
                    "Super Left",
                    "Return"
                ]
            )]
        );
    }

    #[test]
    fn each_group_is_sorted_on_its_own() {
        let binds = [
            bind(&[], "q", "Quit", Kind::ExitsSubmap),
            action("x", "X"),
            bind(&[], "ESCAPE", "Leave", Kind::ExitsSubmap),
            action("c", "C"),
        ];

        assert_eq!(
            listed(&binds),
            [
                group(Heading::Actions, &["C", "X"]),
                group(Heading::Exit, &["Quit", "Leave"]),
            ]
        );
    }

    /// An undescribed Action in the `resize` Submap running `action`.
    fn undescribed(key: &str, action: &str) -> Bind {
        Bind {
            description: None,
            action: action.into(),
            ..self::action(key, "")
        }
    }

    #[test]
    fn a_hint_without_a_description_is_labelled_with_its_dispatcher() {
        assert_eq!(
            listed(&[undescribed("L", "HL.Dispatcher(resize)")]),
            [group(Heading::Actions, &["resize"])]
        );
    }

    #[test]
    fn a_lua_function_without_a_description_still_gets_a_label() {
        assert_eq!(
            listed(&[undescribed("M", "function: 0x575e3e829010")]),
            [group(Heading::Actions, &["Lua function"])]
        );
    }

    #[test]
    fn any_other_action_without_a_description_is_labelled_with_its_text() {
        assert_eq!(
            listed(&[undescribed("K", "spawn kitty")]),
            [group(Heading::Actions, &["spawn kitty"])]
        );
    }

    #[test]
    fn a_description_wins_over_the_dispatcher() {
        let described = Bind {
            action: "HL.Dispatcher(resize)".into(),
            ..action("L", "Grow")
        };

        assert_eq!(listed(&[described]), [group(Heading::Actions, &["Grow"])]);
    }

    #[test]
    fn the_default_layer_lists_nothing() {
        assert_eq!(groups(&[], &[action("L", "Grow")]), []);
    }
}
