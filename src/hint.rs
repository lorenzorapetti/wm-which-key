//! The Hint model: what the Popup lists for the active Submap.

use crate::backend::{Bind, Kind, Modifier};
use crate::config::{General, Override, Overrides};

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
            Kind::EntersSubmap(_) => Heading::Submaps,
            Kind::Action => Heading::Actions,
            Kind::ExitsSubmap => Heading::Exit,
        }
    }
}

/// What the Popup shows: the Breadcrumb above the grouped Hints.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Model {
    /// One chip per Submap in the stack, outermost first.
    pub breadcrumb: Vec<Chip>,
    /// The active Submap's Hints, grouped by heading in listing order.
    pub groups: Vec<Group>,
}

/// One Submap in the Breadcrumb.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chip {
    /// The Submap's name.
    pub name: String,
    /// Whether this is the active Submap, highlighted, rather than an
    /// enclosing one, dimmed.
    pub active: bool,
}

/// The Popup model for `stack`: its Breadcrumb, whose last chip is the
/// active Submap, and the active Submap's grouped Hints, corrected by
/// `overrides`, as `general` asks.
pub fn model(stack: &[String], binds: &[Bind], overrides: &Overrides, general: &General) -> Model {
    let breadcrumb = stack
        .iter()
        .enumerate()
        .map(|(i, name)| Chip {
            name: name.clone(),
            active: i + 1 == stack.len(),
        })
        .collect();
    Model {
        breadcrumb,
        groups: groups(stack, binds, overrides, general),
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
    /// The key combination as keycaps in drawing order: one per modifier,
    /// then the key, as in `◆ ⇧ Q`.
    pub keys: Vec<String>,
}

/// The Hints of the active Submap, the last of `stack`, grouped by heading
/// in listing order, each corrected by its Override in `overrides`. Empty
/// groups are left out, and so is the Exit group unless `general` shows
/// exits. The default layer, an empty stack, has none.
pub fn groups(
    stack: &[String],
    binds: &[Bind],
    overrides: &Overrides,
    general: &General,
) -> Vec<Group> {
    let Some(active) = stack.last() else {
        return Vec::new();
    };
    let mut binds: Vec<(&Bind, Option<&Override>)> = binds
        .iter()
        .filter(|bind| &bind.submap == active)
        .map(|bind| (bind, overrides.get(active, &bind.combo())))
        .filter(|(_, over)| !over.is_some_and(|over| over.hide))
        .collect();
    binds.sort_by_cached_key(|(bind, _)| sort_key(bind));
    Heading::ALL
        .into_iter()
        .filter(|&heading| heading != Heading::Exit || general.show_exits)
        .filter_map(|heading| {
            let hints: Vec<Hint> = binds
                .iter()
                .filter(|(bind, over)| Heading::of(kind(bind, *over)) == heading)
                .map(|&(bind, over)| hint(bind, over))
                .collect();
            (!hints.is_empty()).then_some(Group { heading, hints })
        })
        .collect()
}

/// What `bind` does, as its Override corrects it, which decides its
/// Hint's group.
fn kind<'a>(bind: &'a Bind, over: Option<&'a Override>) -> &'a Kind {
    over.and_then(|over| over.kind.as_ref())
        .unwrap_or(&bind.kind)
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

/// The Hint for `bind`, with the label its Override gives, if any.
fn hint(bind: &Bind, over: Option<&Override>) -> Hint {
    Hint {
        label: over
            .and_then(|over| over.label.clone())
            .unwrap_or_else(|| label(bind)),
        keys: keycaps(bind),
    }
}

/// The Bind's description; else its Hyprland dispatcher's name, `resize`
/// for `HL.Dispatcher(resize)`; else "Lua function" for a Lua
/// `function: 0x…`; else its Umbriel action text cleaned up. Every Bind
/// gets a label, so none is hidden for lack of one.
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
    umbriel_label(&bind.action)
}

/// An Umbriel action's text made readable: `spawn` gives the program's
/// file name and its arguments (`spawn /usr/bin/kitty -1` → "kitty -1"),
/// `submap <name>` the Submap entered, and any other action its words in
/// sentence case, then its arguments (`window-focus-left` → "Window
/// focus left").
fn umbriel_label(action: &str) -> String {
    let (name, args) = action.split_once(' ').unwrap_or((action, ""));
    let args = args.trim();
    match name {
        "spawn" => {
            let (program, rest) = args.split_once(' ').unwrap_or((args, ""));
            let program = program.rsplit('/').next().unwrap_or(program);
            [program, rest.trim()].join(" ").trim_end().to_owned()
        }
        "submap" if !args.is_empty() && args != "reset" => args.to_owned(),
        _ => {
            let mut words = name.replace('-', " ");
            if let Some(first) = words.get(..1) {
                words.replace_range(..1, &first.to_uppercase());
            }
            [words.as_str(), args].join(" ").trim_end().to_owned()
        }
    }
}

/// The Bind's keycaps: each modifier's symbol, then the key, a single
/// character upper-cased and a named key shortened.
fn keycaps(bind: &Bind) -> Vec<String> {
    bind.modifiers
        .iter()
        .map(|&modifier| symbol(modifier).to_owned())
        .chain([keycap(&bind.key)])
        .collect()
}

/// A modifier's keycap.
fn symbol(modifier: Modifier) -> &'static str {
    match modifier {
        Modifier::Super => "◆",
        Modifier::Shift => "⇧",
        Modifier::Ctrl => "⌃",
        Modifier::Alt => "⌥",
    }
}

/// A key's keycap. Compositors differ in how they case key names, so named
/// keys are matched whatever their case.
fn keycap(key: &str) -> String {
    let mut chars = key.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        return c.to_uppercase().collect();
    }
    let short = match key.to_lowercase().as_str() {
        "return" => "↵",
        "escape" => "Esc",
        "backspace" => "⌫",
        "delete" => "Del",
        "plus" => "+",
        "minus" => "-",
        "bracketright" => "]",
        "bracketleft" => "[",
        _ => key,
    };
    short.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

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
        groups(
            &stack("resize"),
            binds,
            &Overrides::default(),
            &General::default(),
        )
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
            bind(&[], "M", "Move", Kind::EntersSubmap("move".into())),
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
    fn an_umbriel_action_is_labelled_with_its_cleaned_up_text() {
        let binds = [
            undescribed("A", "spawn kitty"),
            undescribed(
                "B",
                "spawn /nix/store/xa7zgbzsm0vsi8ikp7x3h6fp8nzmkyd2-vicinae-0.30.1/bin/vicinae toggle",
            ),
            undescribed("C", "window-focus-left"),
            undescribed("D", "workspace-switch --index 1"),
            undescribed("E", "submap resize"),
            undescribed("F", "submap reset"),
        ];

        assert_eq!(
            listed(&binds),
            [group(
                Heading::Actions,
                &[
                    "kitty",
                    "vicinae toggle",
                    "Window focus left",
                    "Workspace switch --index 1",
                    "resize",
                    "Submap reset",
                ]
            )]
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

    /// The keycaps of the Hint for one Action Bind.
    fn keycaps(modifiers: &[Modifier], key: &str) -> Vec<String> {
        let groups = groups(
            &stack("resize"),
            &[bind(modifiers, key, "", Kind::Action)],
            &Overrides::default(),
            &General::default(),
        );
        groups[0].hints[0].keys.clone()
    }

    #[test]
    fn each_modifier_and_the_key_get_a_keycap_with_single_characters_upper_cased() {
        use Modifier::*;
        assert_eq!(keycaps(&[Super, Shift], "h"), ["◆", "⇧", "H"]);
        assert_eq!(keycaps(&[Ctrl, Alt], "x"), ["⌃", "⌥", "X"]);
    }

    #[test]
    fn named_keys_are_shortened_whatever_their_case() {
        let shown: Vec<Vec<String>> = [
            "ESCAPE",
            "Escape",
            "RETURN",
            "BackSpace",
            "Delete",
            "plus",
            "minus",
            "bracketright",
            "BRACKETLEFT",
        ]
        .map(|key| keycaps(&[], key))
        .into();

        assert_eq!(
            shown,
            [
                ["Esc"],
                ["Esc"],
                ["↵"],
                ["⌫"],
                ["Del"],
                ["+"],
                ["-"],
                ["]"],
                ["["]
            ]
        );
    }

    #[test]
    fn other_named_keys_are_shown_as_they_are() {
        assert_eq!(keycaps(&[], "LEFT"), ["LEFT"]);
        assert_eq!(keycaps(&[], "code:10"), ["code:10"]);
    }

    #[test]
    fn the_default_layer_lists_nothing() {
        assert_eq!(
            groups(
                &[],
                &[action("L", "Grow")],
                &Overrides::default(),
                &General::default()
            ),
            []
        );
    }
}
