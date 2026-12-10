//! The user's settings: `config.toml`, read once at startup.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::backend::{Kind, Modifier};

/// Every setting, each with its default.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// How the daemon behaves.
    pub general: General,
    /// How the Popup looks.
    pub theme: Theme,
    /// The `[submap.<name>]` tables: the user's Overrides.
    #[serde(rename = "submap")]
    pub overrides: Overrides,
}

/// The `[general]` table: how the daemon behaves.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct General {
    /// The compositor to talk to; detected from the environment when unset.
    pub backend: Option<Backend>,
    /// How long a Submap stays active before the Popup shows, in
    /// milliseconds. 0 shows it on the next frame.
    pub delay_ms: u64,
    /// Where on the output the Popup sits.
    pub anchor: Anchor,
    /// The gaps between the Popup and the output's edges, in logical
    /// pixels. Only the anchored edges apply.
    pub margin: Margin,
    /// Whether the Popup lists the Exit group.
    pub show_exits: bool,
}

impl Default for General {
    fn default() -> Self {
        Self {
            backend: None,
            delay_ms: 300,
            anchor: Anchor::BottomRight,
            margin: Margin::default(),
            show_exits: true,
        }
    }
}

/// A compositor wm-which-key can talk to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Backend {
    Hyprland,
    Umbriel,
}

/// One of the nine places on an output the Popup can sit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Anchor {
    TopLeft,
    Top,
    TopRight,
    Left,
    Center,
    Right,
    BottomLeft,
    Bottom,
    BottomRight,
}

/// A gap on each edge, in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Margin {
    /// The gap to the output's top edge.
    pub top: u32,
    /// The gap to the output's right edge.
    pub right: u32,
    /// The gap to the output's bottom edge.
    pub bottom: u32,
    /// The gap to the output's left edge.
    pub left: u32,
}

impl Default for Margin {
    fn default() -> Self {
        Self {
            top: 12,
            right: 12,
            bottom: 12,
            left: 12,
        }
    }
}

/// The `[theme]` table: how the Popup looks. Sizes are in logical pixels
/// and font sizes in points.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Theme {
    /// The family of labels, headings and the Breadcrumb.
    pub font_family: String,
    /// The family of keycaps.
    pub keycap_font_family: String,
    /// The size of labels, in points.
    pub font_size: f64,
    /// The size of the Breadcrumb chips' text, in points.
    pub breadcrumb_font_size: f64,
    /// The size of the keycaps' text, in points.
    pub keycap_font_size: f64,
    /// The Popup's least width, padding included.
    pub min_width: u32,
    /// The Popup's greatest width, padding included. Overlong labels are
    /// cut with `…` to fit it; keycaps never are.
    pub max_width: u32,
    /// The space between the Popup's border and its content.
    pub padding: u32,
    /// The Popup's fill.
    pub background: Colour,
    /// The colour of the Popup's border.
    pub border_color: Colour,
    /// The width of the Popup's border; 0 draws none.
    pub border_width: u32,
    /// The radius of the Popup's corners.
    pub border_radius: u32,
    /// The colour of Action labels.
    pub foreground: Colour,
    /// The colour of labels that enter a Submap.
    pub submap_color: Colour,
    /// The colour of labels that leave the Submap.
    pub exit_color: Colour,
    /// The colour of the enclosing Breadcrumb chips, the `›` between
    /// chips and the `… N more` row.
    pub dim_color: Colour,
    /// The text colour of the active Submap's Breadcrumb chip.
    pub breadcrumb_active_fg: Colour,
    /// The fill of the active Submap's Breadcrumb chip.
    pub breadcrumb_active_bg: Colour,
    /// The colour of the group headings.
    pub heading_color: Colour,
    /// The size of the group headings, in points.
    pub heading_size: f64,
    /// The keycaps' text colour.
    pub keycap_fg: Colour,
    /// The keycaps' fill.
    pub keycap_bg: Colour,
    /// The colour of the keycaps' border.
    pub keycap_border: Colour,
    /// The radius of the keycaps' corners.
    pub keycap_radius: u32,
    /// The space between two keycaps.
    pub keycap_gap: u32,
    /// The least space between a label and its keycaps.
    pub label_gap: u32,
    /// The space between two rows.
    pub row_gap: u32,
    /// The space between two groups.
    pub section_gap: u32,
    /// The space between the Breadcrumb and the first group.
    pub breadcrumb_gap: u32,
}

/// The defaults: the Catppuccin Mocha palette.
impl Default for Theme {
    fn default() -> Self {
        let rgb = |r, g, b| Colour { r, g, b, a: 0xff };
        Self {
            font_family: "sans-serif".into(),
            keycap_font_family: "monospace".into(),
            font_size: 11.0,
            breadcrumb_font_size: 9.0,
            keycap_font_size: 10.0,
            min_width: 0,
            max_width: 480,
            padding: 12,
            background: rgb(0x1e, 0x1e, 0x2e),
            border_color: rgb(0x45, 0x47, 0x5a),
            border_width: 2,
            border_radius: 12,
            foreground: rgb(0xcd, 0xd6, 0xf4),
            submap_color: rgb(0x89, 0xb4, 0xfa),
            exit_color: rgb(0xf3, 0x8b, 0xa8),
            dim_color: rgb(0x7f, 0x84, 0x9c),
            breadcrumb_active_fg: rgb(0x1e, 0x1e, 0x2e),
            breadcrumb_active_bg: rgb(0xcb, 0xa6, 0xf7),
            heading_color: rgb(0x7f, 0x84, 0x9c),
            heading_size: 8.0,
            keycap_fg: rgb(0xf9, 0xe2, 0xaf),
            keycap_bg: rgb(0x31, 0x32, 0x44),
            keycap_border: rgb(0x45, 0x47, 0x5a),
            keycap_radius: 4,
            keycap_gap: 3,
            label_gap: 24,
            row_gap: 4,
            section_gap: 16,
            breadcrumb_gap: 16,
        }
    }
}

/// The Overrides, by Submap name and then key combination.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(transparent)]
pub struct Overrides(BTreeMap<String, Table>);

impl Overrides {
    /// The Override of the Bind on `combo` in `submap`, if there is one.
    pub fn get(&self, submap: &str, combo: &Combo) -> Option<&Override> {
        self.0.get(submap)?.0.get(combo)
    }

    /// Every Override with its Submap and key combination, sorted by both.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Combo, &Override)> {
        self.0.iter().flat_map(|(submap, overrides)| {
            overrides
                .0
                .iter()
                .map(move |(combo, over)| (submap.as_str(), combo, over))
        })
    }
}

/// One `[submap.<name>]` table: the Overrides of one Submap, by key
/// combination. Two keys written differently for the same combination
/// are an error, since one would silently replace the other; `parse`
/// reports the first such key found, from `repeated`.
#[derive(Debug, Clone, Default, PartialEq)]
struct Table(BTreeMap<Combo, Override>, Option<Repeated>);

/// A key that names a combination an earlier key of its table named.
#[derive(Debug, Clone, PartialEq)]
struct Repeated {
    /// Where the key starts in the file, in bytes.
    start: usize,
    /// The key as written.
    text: String,
    /// The combination both keys name.
    combo: Combo,
}

impl<'de> Deserialize<'de> for Table {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;

        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = Table;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a table of Overrides by key combination")
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Table, A::Error> {
                // Errors raised here would point at the whole table, so a
                // repeat is kept for `parse` to report at its own key.
                let mut table = Table::default();
                while let Some(key) = map.next_key::<toml::Spanned<Written>>()? {
                    let start = key.span().start;
                    let Written { text, combo } = key.into_inner();
                    match table.0.entry(combo) {
                        Entry::Vacant(entry) => {
                            entry.insert(map.next_value()?);
                        }
                        Entry::Occupied(entry) => {
                            let combo = entry.key().clone();
                            table.1.get_or_insert(Repeated { start, text, combo });
                            map.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(table)
            }
        }

        deserializer.deserialize_map(Visitor)
    }
}

/// A key combination as written, with its normal form.
struct Written {
    text: String,
    combo: Combo,
}

impl<'de> Deserialize<'de> for Written {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        let combo = Combo::parse(&text).map_err(serde::de::Error::custom)?;
        Ok(Self { text, combo })
    }
}

/// The user's correction to how one Bind appears as a Hint.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(try_from = "WrittenOverride")]
pub struct Override {
    /// The Hint's label, in place of the one made from the Bind.
    pub label: Option<String>,
    /// Whether the Hint is left out of the Popup.
    pub hide: bool,
    /// What the Bind does, in place of what the backend made of it, which
    /// moves the Hint to that kind's group.
    pub kind: Option<Kind>,
}

/// An Override as written, where `kind` and `enters` are two keys for
/// one setting.
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct WrittenOverride {
    label: Option<String>,
    hide: bool,
    kind: Option<WrittenKind>,
    /// The Submap the Bind enters, which moves its Hint to the Submaps
    /// group.
    enters: Option<String>,
}

/// The kinds an Override's `kind` names; entering is written `enters`.
#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum WrittenKind {
    Exit,
    Action,
}

impl TryFrom<WrittenOverride> for Override {
    type Error = &'static str;

    fn try_from(written: WrittenOverride) -> Result<Self, Self::Error> {
        let kind = match (written.kind, written.enters) {
            (Some(_), Some(_)) => {
                return Err("an Override takes `kind` or `enters`, not both");
            }
            (Some(WrittenKind::Exit), None) => Some(Kind::ExitsSubmap),
            (Some(WrittenKind::Action), None) => Some(Kind::Action),
            (None, Some(submap)) => Some(Kind::EntersSubmap(submap)),
            (None, None) => None,
        };
        Ok(Self {
            label: written.label,
            hide: written.hide,
            kind,
        })
    }
}

/// Each modifier as an Override's key combination names it, in keycap
/// order.
const MODIFIER_NAMES: [(Modifier, &str); 4] = [
    (Modifier::Super, "SUPER"),
    (Modifier::Shift, "SHIFT"),
    (Modifier::Ctrl, "CTRL"),
    (Modifier::Alt, "ALT"),
];

/// A key combination in its normal form: the modifiers as a set and the
/// key's xkb keysym name, whatever its case. Written `SUPER+SHIFT+h`,
/// modifiers in any order and any case.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Combo {
    /// The modifiers in keycap order, each once.
    modifiers: Vec<Modifier>,
    /// The key, lower-cased.
    key: String,
}

impl Combo {
    /// The combination of `modifiers`, in any order, and `key`.
    pub fn new(modifiers: impl IntoIterator<Item = Modifier>, key: &str) -> Self {
        let mut modifiers: Vec<Modifier> = modifiers.into_iter().collect();
        modifiers.sort();
        modifiers.dedup();
        Self {
            modifiers,
            key: key.to_lowercase(),
        }
    }

    /// The combination written `text`, such as `SUPER+SHIFT+H`.
    pub fn parse(text: &str) -> Result<Self, String> {
        let invalid = |why: &str| format!("invalid key combination `{text}`: {why}");
        let (modifiers, key) = match text.rsplit_once('+') {
            Some((modifiers, key)) => (modifiers.split('+').collect(), key),
            None => (Vec::new(), text),
        };
        if key.is_empty() {
            return Err(invalid("it has no key"));
        }
        let modifiers = modifiers
            .into_iter()
            .map(|name| {
                MODIFIER_NAMES
                    .iter()
                    .find(|(_, known)| known.eq_ignore_ascii_case(name))
                    .map(|&(modifier, _)| modifier)
                    .ok_or_else(|| {
                        invalid(&format!("`{name}` is not one of SUPER, SHIFT, CTRL, ALT"))
                    })
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self::new(modifiers, key))
    }
}

impl std::fmt::Display for Combo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (modifier, name) in MODIFIER_NAMES {
            if self.modifiers.contains(&modifier) {
                write!(f, "{name}+")?;
            }
        }
        f.write_str(&self.key.to_uppercase())
    }
}

impl<'de> Deserialize<'de> for Combo {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Combo::parse(&String::deserialize(deserializer)?).map_err(serde::de::Error::custom)
    }
}

/// A colour with alpha, one byte per channel, written `#rrggbb` or
/// `#rrggbbaa`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Colour {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl<'de> Deserialize<'de> for Colour {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Colour::from_hex(&text).ok_or_else(|| {
            serde::de::Error::custom(format!(
                "invalid colour `{text}`, expected `#rrggbb` or `#rrggbbaa`"
            ))
        })
    }
}

impl Colour {
    /// The colour written `#rrggbb`, opaque, or `#rrggbbaa`.
    fn from_hex(text: &str) -> Option<Self> {
        let hex = text.strip_prefix('#')?;
        if !matches!(hex.len(), 6 | 8) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let channel = |i: usize| {
            hex.get(i..i + 2)
                .map(|c| u8::from_str_radix(c, 16).unwrap())
        };
        Some(Self {
            r: channel(0)?,
            g: channel(2)?,
            b: channel(4)?,
            a: channel(6).unwrap_or(0xff),
        })
    }
}

/// Why the settings in a `config.toml` are invalid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    /// The 1-based line the problem is on, when it is on one.
    pub line: Option<usize>,
    /// What is wrong, without the line.
    pub message: String,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.line {
            Some(line) => write!(f, "line {line}: {}", self.message),
            None => f.write_str(&self.message),
        }
    }
}

impl std::error::Error for Error {}

/// Why a `config.toml` could not be loaded.
#[derive(Debug)]
pub enum LoadError {
    /// The file is there but could not be read.
    Read(io::Error),
    /// The file holds invalid settings.
    Invalid(Error),
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoadError::Read(e) => e.fmt(f),
            LoadError::Invalid(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for LoadError {}

/// Where `config.toml` is looked for when no `--config` is given:
/// `$XDG_CONFIG_HOME/wm-which-key/config.toml`, falling back to
/// `~/.config` when that is unset, empty or relative, as the XDG base
/// directory spec says. None when neither is known.
pub fn default_path(var: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    let absolute = |name: &str| {
        var(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    let config_home =
        absolute("XDG_CONFIG_HOME").or_else(|| Some(absolute("HOME")?.join(".config")))?;
    Some(config_home.join("wm-which-key").join("config.toml"))
}

/// The settings in the file at `path`, or the defaults if there is no
/// such file.
pub fn load(path: &Path) -> Result<Config, LoadError> {
    match std::fs::read_to_string(path) {
        Ok(text) => parse(&text).map_err(LoadError::Invalid),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Config::default()),
        Err(e) => Err(LoadError::Read(e)),
    }
}

/// The settings written in `text`, the contents of a `config.toml`.
pub fn parse(text: &str) -> Result<Config, Error> {
    let line = |start: usize| text[..start].matches('\n').count() + 1;
    let config: Config = toml::from_str(text).map_err(|e: toml::de::Error| Error {
        line: e.span().map(|span| line(span.start)),
        message: e.message().trim_end().to_owned(),
    })?;
    let repeated = config
        .overrides
        .0
        .values()
        .filter_map(|table| table.1.as_ref());
    match repeated.min_by_key(|repeated| repeated.start) {
        Some(Repeated { start, text, combo }) => Err(Error {
            line: Some(line(*start)),
            message: format!("`{text}` is the key combination {combo} again"),
        }),
        None => Ok(config),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rgb(hex: u32) -> Colour {
        let [_, r, g, b] = hex.to_be_bytes();
        Colour { r, g, b, a: 0xff }
    }

    #[test]
    fn an_empty_file_gives_the_defaults() {
        let config = parse("").expect("an empty file is valid");

        assert_eq!(
            config.general,
            General {
                backend: None,
                delay_ms: 300,
                anchor: Anchor::BottomRight,
                margin: Margin {
                    top: 12,
                    right: 12,
                    bottom: 12,
                    left: 12
                },
                show_exits: true,
            }
        );
        let theme = &config.theme;
        assert_eq!(
            (
                theme.font_family.as_str(),
                theme.keycap_font_family.as_str(),
                theme.font_size,
                theme.breadcrumb_font_size,
                theme.keycap_font_size
            ),
            ("sans-serif", "monospace", 11.0, 9.0, 10.0)
        );
        assert_eq!((theme.min_width, theme.max_width), (0, 480));
        assert_eq!((theme.keycap_gap, theme.breadcrumb_gap), (3, 16));
        assert_eq!(
            [
                theme.background,
                theme.foreground,
                theme.dim_color,
                theme.submap_color,
                theme.exit_color,
                theme.keycap_fg,
                theme.border_color
            ],
            [
                0x1e1e2e, 0xcdd6f4, 0x7f849c, 0x89b4fa, 0xf38ba8, 0xf9e2af, 0x45475a
            ]
            .map(rgb)
        );
    }

    #[test]
    fn an_unknown_key_is_an_error_on_its_line() {
        let error = parse("[general]\nshow_exits = false\nshow_exit = true\n").unwrap_err();

        assert_eq!(error.line, Some(3));
        assert!(error.message.contains("show_exit"), "{error}");
    }

    #[test]
    fn an_unknown_table_is_an_error_on_its_line() {
        let error = parse("[general]\ndelay_ms = 0\n\n[colours]\n").unwrap_err();

        assert_eq!(error.line, Some(4));
        assert!(error.message.contains("colours"), "{error}");
    }

    #[test]
    fn a_wrong_type_is_an_error_on_its_line() {
        let error = parse("[general]\ndelay_ms = \"fast\"\n").unwrap_err();

        assert_eq!(error.line, Some(2));
        assert_eq!(error.to_string().lines().count(), 1, "{error}");
        assert!(error.to_string().starts_with("line 2: "), "{error}");
    }

    #[test]
    fn written_settings_replace_their_defaults_only() {
        let config = parse(
            "[general]\n\
             backend = \"umbriel\"\n\
             anchor = \"bottom-left\"\n\
             margin = { bottom = 40 }\n\
             show_exits = false\n\
             [theme]\n\
             font_size = 13\n\
             background = \"#11111bcc\"\n\
             foreground = \"#FFFFFF\"\n",
        )
        .unwrap();

        assert_eq!(config.general.backend, Some(Backend::Umbriel));
        assert_eq!(config.general.anchor, Anchor::BottomLeft);
        assert_eq!(
            config.general.margin,
            Margin {
                top: 12,
                right: 12,
                bottom: 40,
                left: 12
            }
        );
        assert!(!config.general.show_exits);
        assert_eq!(config.general.delay_ms, 300);
        assert_eq!(config.theme.font_size, 13.0);
        assert_eq!(
            config.theme.background,
            Colour {
                r: 0x11,
                g: 0x11,
                b: 0x1b,
                a: 0xcc
            }
        );
        assert_eq!(config.theme.foreground, rgb(0xffffff));
        assert_eq!(config.theme.max_width, 480);
    }

    #[test]
    fn every_theme_key_is_read() {
        let config = parse(
            "[theme]\n\
             font_family = \"Inter, sans-serif\"\n\
             keycap_font_family = \"JetBrains Mono\"\n\
             font_size = 12.5\n\
             breadcrumb_font_size = 8.5\n\
             keycap_font_size = 9.5\n\
             min_width = 200\n\
             max_width = 600\n\
             padding = 16\n\
             background = \"#000001\"\n\
             border_color = \"#000002\"\n\
             border_width = 1\n\
             border_radius = 6\n\
             foreground = \"#000003\"\n\
             submap_color = \"#000004\"\n\
             exit_color = \"#000005\"\n\
             dim_color = \"#000006\"\n\
             breadcrumb_active_fg = \"#000007\"\n\
             breadcrumb_active_bg = \"#000008\"\n\
             heading_color = \"#000009\"\n\
             heading_size = 9\n\
             keycap_fg = \"#00000a\"\n\
             keycap_bg = \"#00000b\"\n\
             keycap_border = \"#00000c\"\n\
             keycap_radius = 2\n\
             keycap_gap = 5\n\
             label_gap = 30\n\
             row_gap = 6\n\
             section_gap = 14\n\
             breadcrumb_gap = 20\n",
        )
        .unwrap();

        assert_eq!(
            config.theme,
            Theme {
                font_family: "Inter, sans-serif".into(),
                keycap_font_family: "JetBrains Mono".into(),
                font_size: 12.5,
                breadcrumb_font_size: 8.5,
                keycap_font_size: 9.5,
                min_width: 200,
                max_width: 600,
                padding: 16,
                background: rgb(0x000001),
                border_color: rgb(0x000002),
                border_width: 1,
                border_radius: 6,
                foreground: rgb(0x000003),
                submap_color: rgb(0x000004),
                exit_color: rgb(0x000005),
                dim_color: rgb(0x000006),
                breadcrumb_active_fg: rgb(0x000007),
                breadcrumb_active_bg: rgb(0x000008),
                heading_color: rgb(0x000009),
                heading_size: 9.0,
                keycap_fg: rgb(0x00000a),
                keycap_bg: rgb(0x00000b),
                keycap_border: rgb(0x00000c),
                keycap_radius: 2,
                keycap_gap: 5,
                label_gap: 30,
                row_gap: 6,
                section_gap: 14,
                breadcrumb_gap: 20,
            }
        );
    }

    #[test]
    fn a_malformed_colour_is_an_error_on_its_line() {
        for colour in ["blue", "#12345", "#1234567", "123456", "#12345g"] {
            let error = parse(&format!("[theme]\n\nbackground = \"{colour}\"\n")).unwrap_err();

            assert_eq!(error.line, Some(3), "{colour}: {error}");
            assert!(error.message.contains(colour), "{error}");
        }
    }

    #[test]
    fn override_key_combinations_ignore_case_and_modifier_order() {
        let config = parse(
            "[submap.resize]\n\
             \"shift+super+h\" = { label = \"Grow\" }\n",
        )
        .unwrap();

        let combo = Combo::parse("SUPER+SHIFT+H").unwrap();
        assert_eq!(
            config.overrides.get("resize", &combo),
            Some(&Override {
                label: Some("Grow".into()),
                hide: false,
                kind: None,
            })
        );
    }

    #[test]
    fn an_override_can_set_the_kind_of_its_hint() {
        let config = parse(
            "[submap.resize]\n\
             \"SUPER+Q\" = { kind = \"exit\" }\n\
             \"SUPER+A\" = { kind = \"action\" }\n\
             \"SUPER+M\" = { enters = \"move\" }\n\
             \"SUPER+L\" = { label = \"Grow\" }\n",
        )
        .unwrap();

        let kind = |combo: &str| {
            let combo = Combo::parse(combo).unwrap();
            config.overrides.get("resize", &combo).unwrap().kind.clone()
        };
        assert_eq!(kind("SUPER+Q"), Some(Kind::ExitsSubmap));
        assert_eq!(kind("SUPER+A"), Some(Kind::Action));
        assert_eq!(kind("SUPER+M"), Some(Kind::EntersSubmap("move".into())));
        assert_eq!(kind("SUPER+L"), None);
    }

    #[test]
    fn an_override_kind_must_be_exit_or_action() {
        let error = parse("[submap.resize]\n\"SUPER+M\" = { kind = \"enters\" }\n").unwrap_err();

        assert_eq!(error.line, Some(2), "{error}");
    }

    #[test]
    fn an_override_with_both_kind_and_enters_is_an_error_on_its_line() {
        let error = parse(
            "[submap.resize]\n\
             \"SUPER+L\" = { label = \"Grow\" }\n\
             \"SUPER+M\" = { kind = \"exit\", enters = \"move\" }\n",
        )
        .unwrap_err();

        assert_eq!(error.line, Some(3), "{error}");
        assert!(error.message.contains("kind"), "{error}");
        assert!(error.message.contains("enters"), "{error}");
    }

    #[test]
    fn an_unknown_modifier_in_an_override_is_an_error_on_its_line() {
        let error = parse("[submap.resize]\n\"HYPER+H\" = { hide = true }\n").unwrap_err();

        assert_eq!(error.line, Some(2));
        assert!(error.message.contains("HYPER"), "{error}");
    }

    #[test]
    fn two_overrides_of_the_same_key_combination_are_an_error_on_the_second() {
        let error = parse(
            "[submap.resize]\n\
             \"SUPER+SHIFT+H\" = { hide = true }\n\
             \"shift+super+h\" = { label = \"Left\" }\n",
        )
        .unwrap_err();

        assert_eq!(error.line, Some(3), "{error}");
        assert!(error.message.contains("shift+super+h"), "{error}");
    }

    #[test]
    fn a_backend_must_be_hyprland_or_umbriel() {
        let error = parse("[general]\nbackend = \"sway\"\n").unwrap_err();

        assert_eq!(error.line, Some(2));
        assert!(error.message.contains("hyprland"), "{error}");
        assert!(error.message.contains("umbriel"), "{error}");
    }

    #[test]
    fn an_anchor_must_be_one_of_the_nine() {
        let error = parse("[general]\nanchor = \"middle\"\n").unwrap_err();

        assert_eq!(error.line, Some(2));
        assert!(error.message.contains("top-right"), "{error}");
    }
}
