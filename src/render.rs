//! Draws the Popup's content into pixels, away from any Wayland surface.

use pangocairo::{cairo, pango};

use crate::hint::{Chip, Group, Heading, Model};

/// The text's font.
const FONT: &str = "Sans 11";
/// The group headings' font, smaller than the text's.
const HEADING_FONT: &str = "Sans Bold 8";
/// The Popup's least width, padding included, in logical pixels.
const MIN_WIDTH: i32 = 0;
/// The Popup's greatest width, padding included, in logical pixels.
/// Overlong labels are ellipsised to fit it.
const MAX_WIDTH: i32 = 480;
/// The space between the Popup's edge and its rows, in pixels.
const PADDING: i32 = 12;
/// The space between two rows, and between a heading and its first row.
const ROW_GAP: i32 = 4;
/// The space between the last row of a group and the next heading.
const SECTION_GAP: i32 = 10;
/// The least space between a label and its keys.
const COLUMN_GAP: i32 = 24;
/// The mark after the label of a Hint that enters a Submap.
const ENTERS_MARK: &str = " ▸";
/// The Popup's fill: Catppuccin Mocha base.
const BACKGROUND: Rgb = Rgb(0x1e, 0x1e, 0x2e);
/// The headings' colour: Catppuccin Mocha subtext 0.
const HEADING: Rgb = Rgb(0xa6, 0xad, 0xc8);
/// The colour of Action labels: Catppuccin Mocha text.
const LABEL: Rgb = Rgb(0xcd, 0xd6, 0xf4);
/// The colour of labels that enter a Submap: Catppuccin Mocha mauve.
const SUBMAP: Rgb = Rgb(0xcb, 0xa6, 0xf7);
/// The colour of labels that leave the Submap: Catppuccin Mocha red.
const EXIT: Rgb = Rgb(0xf3, 0x8b, 0xa8);
/// The Breadcrumb chips' font.
const CHIP_FONT: &str = "Sans 9";
/// The space between a chip's text and its left and right edges.
const CHIP_PADDING_X: i32 = 8;
/// The space between a chip's text and its top and bottom edges.
const CHIP_PADDING_Y: i32 = 2;
/// The space between a chip and the separator on either side of it.
const CHIP_GAP: i32 = 6;
/// The chip that stands for the enclosing Submaps cut from an overlong
/// Breadcrumb.
const CHIP_ELLIPSIS: &str = "…";
/// What joins two chips.
const CHIP_SEPARATOR: &str = "›";
/// The active chip's fill: Catppuccin Mocha mauve.
const CHIP_ACTIVE_FILL: Rgb = Rgb(0xcb, 0xa6, 0xf7);
/// The active chip's text: Catppuccin Mocha base.
const CHIP_ACTIVE_TEXT: Rgb = Rgb(0x1e, 0x1e, 0x2e);
/// The enclosing chips' fill: Catppuccin Mocha surface 0.
const CHIP_DIM_FILL: Rgb = Rgb(0x31, 0x32, 0x44);
/// The enclosing chips' text: Catppuccin Mocha overlay 1.
const CHIP_DIM_TEXT: Rgb = Rgb(0x7f, 0x84, 0x9c);
/// The separators' colour: Catppuccin Mocha overlay 0.
const CHIP_SEPARATOR_COLOUR: Rgb = Rgb(0x6c, 0x70, 0x86);
/// The keycaps' font.
const KEYCAP_FONT: &str = "Monospace 10";
/// The space between two keycaps.
const KEYCAP_GAP: i32 = 4;
/// The space between a keycap's text and its left and right edges.
const KEYCAP_PADDING_X: i32 = 5;
/// The space between a keycap's text and its top and bottom edges.
const KEYCAP_PADDING_Y: i32 = 1;
/// The radius of a keycap's corners.
const KEYCAP_RADIUS: f64 = 4.0;
/// The keycaps' text colour: Catppuccin Mocha blue.
const KEYCAP_TEXT: Rgb = Rgb(0x89, 0xb4, 0xfa);
/// The keycaps' fill: Catppuccin Mocha surface 0.
const KEYCAP_FILL: Rgb = Rgb(0x31, 0x32, 0x44);
/// The keycaps' border: Catppuccin Mocha surface 1.
const KEYCAP_BORDER: Rgb = Rgb(0x45, 0x47, 0x5a);

/// An opaque colour, one byte per channel.
#[derive(Clone, Copy)]
struct Rgb(u8, u8, u8);

impl Rgb {
    fn set_on(self, cr: &cairo::Context) {
        let channel = |c: u8| f64::from(c) / 255.0;
        cr.set_source_rgb(channel(self.0), channel(self.1), channel(self.2));
    }
}

/// The Popup's pixels, sized to its content.
#[derive(Debug)]
pub struct Frame {
    /// The width in pixels.
    pub width: u32,
    /// The height in pixels.
    pub height: u32,
    /// Rows of `width` pixels with no padding between them, each pixel
    /// premultiplied ARGB in native byte order: `wl_shm`'s `Argb8888` on
    /// a little-endian machine.
    pub pixels: Vec<u8>,
}

/// Draws the background, the Breadcrumb as a header of chips, then each
/// group: a small uppercase heading, then one row per Hint, the label on
/// the left and its keycaps right-aligned, into a frame just big enough to
/// hold them, between `MIN_WIDTH` and `MAX_WIDTH` wide. Labels too long
/// for the maximum are ellipsised, and so is the Breadcrumb from the left;
/// keycaps are never cut, so the widest ones may push past it.
pub fn render(model: &Model) -> Frame {
    // Layouts only need a context for its font options; a 1x1 image is
    // enough to measure on, and they draw on any other context later.
    let scratch = cairo::ImageSurface::create(cairo::Format::ARgb32, 1, 1)
        .expect("cairo allocates a 1x1 image");
    let scratch = cairo::Context::new(&scratch).expect("cairo draws on its own image");
    let mut header = Header::new(&scratch, &model.breadcrumb);
    let mut lines = lay_out(&scratch, &model.groups);
    let rows = lines.iter().filter_map(|line| line.keys.as_ref());
    let label_width = lines
        .iter()
        .filter(|line| line.keys.is_some())
        .map(|line| line.label_width)
        .max();
    let keys_width = rows.map(Keycaps::width).max();
    let rows_width = match (label_width, keys_width) {
        (Some(label), Some(keys)) => label + COLUMN_GAP + keys,
        _ => 0,
    };
    let headings_width = lines
        .iter()
        .filter(|line| line.keys.is_none())
        .map(|line| line.label_width)
        .max()
        .unwrap_or(0);
    let header_width = header.as_ref().map_or(0, Header::width);
    let natural_width = rows_width.max(headings_width).max(header_width);
    // Keycaps are never cut, so the widest ones may push past the maximum.
    let content_width = ((natural_width + 2 * PADDING).clamp(MIN_WIDTH, MAX_WIDTH) - 2 * PADDING)
        .max(keys_width.unwrap_or(0));
    for line in &mut lines {
        line.fit(content_width);
    }
    if let Some(header) = &mut header {
        header.fit(&scratch, content_width);
    }
    let lines_height: i32 = lines.iter().map(|line| line.gap_above + line.height).sum();
    // The header, then a section's gap before the first group, if any.
    let header_height = match &header {
        Some(header) if !lines.is_empty() => header.height + SECTION_GAP,
        Some(header) => header.height,
        None => 0,
    };
    let content_height = header_height + lines_height;
    let width = content_width + 2 * PADDING;
    let height = content_height + 2 * PADDING;

    let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, width, height)
        .expect("cairo allocates the Popup's image");
    {
        let cr = cairo::Context::new(&surface).expect("cairo draws on its own image");
        BACKGROUND.set_on(&cr);
        cr.paint().expect("cairo paints its own image");

        if let Some(header) = &header {
            header.draw(&cr, PADDING, PADDING);
        }
        let mut y = PADDING + header_height;
        for line in &lines {
            y += line.gap_above;
            let label_y = y + (line.height - line.label_height) / 2;
            cr.move_to(f64::from(PADDING), f64::from(label_y));
            line.colour.set_on(&cr);
            pangocairo::functions::show_layout(&cr, &line.label);
            if let Some(keys) = &line.keys {
                let keys_y = y + (line.height - keys.height) / 2;
                keys.draw(&cr, width - PADDING - keys.width(), keys_y);
            }
            y += line.height;
        }
    }
    surface.flush();

    Frame {
        width: width as u32,
        height: height as u32,
        pixels: packed_pixels(&surface),
    }
}

/// One line of the Popup, laid out but not yet placed: a heading, or a
/// Hint's row.
struct Line {
    /// The heading, or the Hint's label.
    label: pango::Layout,
    colour: Rgb,
    /// The Hint's keycaps; a heading has none.
    keys: Option<Keycaps>,
    /// The label's width in pixels.
    label_width: i32,
    /// The label's height in pixels.
    label_height: i32,
    /// The line's height in pixels.
    height: i32,
    /// The space above the line, in pixels.
    gap_above: i32,
}

impl Line {
    /// Ellipsises the label at its end if the line is wider than `width`
    /// pixels. The keycaps are never cut.
    fn fit(&mut self, width: i32) {
        let keys = self
            .keys
            .as_ref()
            .map_or(0, |keys| keys.width() + COLUMN_GAP);
        let room = (width - keys).max(0);
        if self.label_width <= room {
            return;
        }
        ellipsise(&self.label, room);
        if self.label.pixel_size().0 > room {
            // Not even `…` fits beside the keycaps.
            self.label.set_text("");
        }
        (self.label_width, self.label_height) = self.label.pixel_size();
    }
}

/// Cuts `layout`'s text with `…` at its end to fit `width` pixels.
fn ellipsise(layout: &pango::Layout, width: i32) {
    layout.set_width(width * pango::SCALE);
    layout.set_ellipsize(pango::EllipsizeMode::End);
}

/// Lays out each group's heading and its Hints' labels and keys, in order,
/// measuring on `cr`.
fn lay_out(cr: &cairo::Context, groups: &[Group]) -> Vec<Line> {
    let font = pango::FontDescription::from_string(FONT);
    let heading_font = pango::FontDescription::from_string(HEADING_FONT);
    let keycap_font = pango::FontDescription::from_string(KEYCAP_FONT);
    let text = |text: &str, font: &pango::FontDescription| layout(cr, text, font);

    let mut lines = Vec::new();
    for (i, group) in groups.iter().enumerate() {
        let heading = text(&group.heading.text().to_uppercase(), &heading_font);
        let (label_width, height) = heading.pixel_size();
        lines.push(Line {
            label: heading,
            colour: HEADING,
            keys: None,
            label_width,
            label_height: height,
            height,
            gap_above: if i == 0 { 0 } else { SECTION_GAP },
        });
        let (colour, mark) = match group.heading {
            Heading::Submaps => (SUBMAP, ENTERS_MARK),
            Heading::Actions => (LABEL, ""),
            Heading::Exit => (EXIT, ""),
        };
        for hint in &group.hints {
            let label = text(&format!("{}{mark}", hint.label), &font);
            let keys = Keycaps::new(
                hint.keys
                    .iter()
                    .map(|keycap| text(keycap, &keycap_font))
                    .collect(),
            );
            let (label_width, label_height) = label.pixel_size();
            let height = label_height.max(keys.height);
            lines.push(Line {
                label,
                colour,
                keys: Some(keys),
                label_width,
                label_height,
                height,
                gap_above: ROW_GAP,
            });
        }
    }
    lines
}

/// `text` laid out in `font`, measured on `cr`.
fn layout(cr: &cairo::Context, text: &str, font: &pango::FontDescription) -> pango::Layout {
    let layout = pangocairo::functions::create_layout(cr);
    layout.set_font_description(Some(font));
    layout.set_text(text);
    layout
}

/// The Breadcrumb laid out as a row of chips joined by separators, but not
/// yet placed.
struct Header {
    /// The chips, outermost first.
    chips: Vec<ChipLayout>,
    /// The chips' font.
    font: pango::FontDescription,
    /// The separator drawn between two chips.
    separator: pango::Layout,
    /// The space a separator takes between two chips, with its gaps, in
    /// pixels.
    separator_width: i32,
    /// The chips' height in pixels.
    height: i32,
}

/// One Breadcrumb chip, laid out but not yet placed.
struct ChipLayout {
    /// The Submap's name, or `CHIP_ELLIPSIS` for the enclosing Submaps cut
    /// from an overlong Breadcrumb.
    text: pango::Layout,
    /// The chip's width in pixels.
    width: i32,
    /// Whether the chip is the active Submap's.
    active: bool,
}

impl ChipLayout {
    /// A chip showing `text`, a Submap's name or `CHIP_ELLIPSIS`, laid out
    /// in `font` on `cr`.
    fn new(cr: &cairo::Context, font: &pango::FontDescription, text: &str, active: bool) -> Self {
        let text = layout(cr, text, font);
        let width = Self::width_around(&text);
        Self {
            text,
            width,
            active,
        }
    }

    /// Ellipsises the text so the chip is at most `width` pixels wide.
    fn fit(&mut self, width: i32) {
        ellipsise(&self.text, (width - 2 * CHIP_PADDING_X).max(0));
        self.width = Self::width_around(&self.text);
    }

    /// The width of a chip around `text`, in pixels.
    fn width_around(text: &pango::Layout) -> i32 {
        text.pixel_size().0 + 2 * CHIP_PADDING_X
    }
}

impl Header {
    /// The header for `breadcrumb`, measured on `cr`, or none for an empty
    /// one.
    fn new(cr: &cairo::Context, breadcrumb: &[Chip]) -> Option<Self> {
        if breadcrumb.is_empty() {
            return None;
        }
        let font = pango::FontDescription::from_string(CHIP_FONT);
        let chips: Vec<_> = breadcrumb
            .iter()
            .map(|chip| ChipLayout::new(cr, &font, &chip.name, chip.active))
            .collect();
        let text_height = chips.iter().map(|chip| chip.text.pixel_size().1).max();
        let separator = layout(cr, CHIP_SEPARATOR, &font);
        Some(Self {
            chips,
            font,
            separator_width: separator.pixel_size().0 + 2 * CHIP_GAP,
            separator,
            height: text_height.unwrap_or(0) + 2 * CHIP_PADDING_Y,
        })
    }

    /// The chips' width with the separators between them, in pixels.
    fn width(&self) -> i32 {
        Self::chips_width(&self.chips, self.separator_width)
    }

    /// The width of `chips` with `separator_width` between each two, in
    /// pixels.
    fn chips_width(chips: &[ChipLayout], separator_width: i32) -> i32 {
        let widths: i32 = chips.iter().map(|chip| chip.width).sum();
        widths + chips.len().saturating_sub(1) as i32 * separator_width
    }

    /// Shortens the header to `width` pixels if it is wider: the fewest
    /// enclosing chips, from the left, become a single `…` chip, and if
    /// even that is too wide, the last chip's name is ellipsised.
    fn fit(&mut self, cr: &cairo::Context, width: i32) {
        if self.width() <= width {
            return;
        }
        let enclosing = self.chips.len() - 1;
        if enclosing > 0 {
            let ellipsis = ChipLayout::new(cr, &self.font, CHIP_ELLIPSIS, false);
            // Cutting every enclosing chip is the last resort.
            let fits = |cut: usize| {
                let kept = Self::chips_width(&self.chips[cut..], self.separator_width);
                ellipsis.width + self.separator_width + kept <= width
            };
            let cut = (1..enclosing).find(|&cut| fits(cut)).unwrap_or(enclosing);
            self.chips.splice(..cut, [ellipsis]);
        }
        let overflow = self.width() - width;
        if overflow <= 0 {
            return;
        }
        let last = self.chips.last_mut().expect("a header has a chip");
        last.fit(last.width - overflow);
    }

    /// Draws the chips left to right from `x`, their tops at `y`.
    fn draw(&self, cr: &cairo::Context, x: i32, y: i32) {
        let mut x = x;
        for (i, chip) in self.chips.iter().enumerate() {
            if i > 0 {
                let separator_height = self.separator.pixel_size().1;
                cr.move_to(
                    f64::from(x + CHIP_GAP),
                    f64::from(y + (self.height - separator_height) / 2),
                );
                CHIP_SEPARATOR_COLOUR.set_on(cr);
                pangocairo::functions::show_layout(cr, &self.separator);
                x += self.separator_width;
            }
            let (fill, colour) = if chip.active {
                (CHIP_ACTIVE_FILL, CHIP_ACTIVE_TEXT)
            } else {
                (CHIP_DIM_FILL, CHIP_DIM_TEXT)
            };
            // A pill: the radius is clamped to half the height.
            rounded_rectangle(
                cr,
                f64::from(x),
                f64::from(y),
                f64::from(chip.width),
                f64::from(self.height),
                f64::from(self.height),
            );
            fill.set_on(cr);
            cr.fill().expect("cairo fills on its own image");

            let (text_width, text_height) = chip.text.pixel_size();
            cr.move_to(
                f64::from(x + (chip.width - text_width) / 2),
                f64::from(y + (self.height - text_height) / 2),
            );
            colour.set_on(cr);
            pangocairo::functions::show_layout(cr, &chip.text);
            x += chip.width;
        }
    }
}

/// A Hint's keycaps, laid out but not yet placed: each one's text on a
/// rounded, bordered cap, at least as wide as it is tall.
struct Keycaps {
    /// Each keycap's text and the cap's width in pixels, in drawing order.
    caps: Vec<(pango::Layout, i32)>,
    /// The caps' height in pixels.
    height: i32,
}

impl Keycaps {
    /// Caps for `texts`, each laid out in the keycap font.
    fn new(texts: Vec<pango::Layout>) -> Self {
        let text_height = texts.iter().map(|text| text.pixel_size().1).max();
        let height = text_height.unwrap_or(0) + 2 * KEYCAP_PADDING_Y;
        let caps = texts
            .into_iter()
            .map(|text| {
                let width = (text.pixel_size().0 + 2 * KEYCAP_PADDING_X).max(height);
                (text, width)
            })
            .collect();
        Self { caps, height }
    }

    /// The caps' width with the gaps between them, in pixels.
    fn width(&self) -> i32 {
        let caps: i32 = self.caps.iter().map(|(_, width)| width).sum();
        let gaps = self.caps.len().saturating_sub(1) as i32 * KEYCAP_GAP;
        caps + gaps
    }

    /// Draws the caps left to right from `x`, their tops at `y`.
    fn draw(&self, cr: &cairo::Context, x: i32, y: i32) {
        let mut x = x;
        for (text, width) in &self.caps {
            // Half a pixel in, so the 1-pixel border lands on whole pixels.
            rounded_rectangle(
                cr,
                f64::from(x) + 0.5,
                f64::from(y) + 0.5,
                f64::from(*width - 1),
                f64::from(self.height - 1),
                KEYCAP_RADIUS,
            );
            KEYCAP_FILL.set_on(cr);
            cr.fill_preserve().expect("cairo fills on its own image");
            KEYCAP_BORDER.set_on(cr);
            cr.set_line_width(1.0);
            cr.stroke().expect("cairo strokes on its own image");

            let (text_width, text_height) = text.pixel_size();
            cr.move_to(
                f64::from(x + (width - text_width) / 2),
                f64::from(y + (self.height - text_height) / 2),
            );
            KEYCAP_TEXT.set_on(cr);
            pangocairo::functions::show_layout(cr, text);
            x += width + KEYCAP_GAP;
        }
    }
}

/// Adds a rectangle with corners rounded by `radius`, at most half its
/// width or height, to the path.
fn rounded_rectangle(cr: &cairo::Context, x: f64, y: f64, width: f64, height: f64, radius: f64) {
    use std::f64::consts::{FRAC_PI_2, PI};
    let r = radius.min(width / 2.0).min(height / 2.0);
    cr.new_sub_path();
    cr.arc(x + width - r, y + r, r, -FRAC_PI_2, 0.0);
    cr.arc(x + width - r, y + height - r, r, 0.0, FRAC_PI_2);
    cr.arc(x + r, y + height - r, r, FRAC_PI_2, PI);
    cr.arc(x + r, y + r, r, PI, PI + FRAC_PI_2);
    cr.close_path();
}

/// The image's rows without cairo's stride padding.
fn packed_pixels(surface: &cairo::ImageSurface) -> Vec<u8> {
    let row_bytes = surface.width() as usize * 4;
    let stride = surface.stride() as usize;
    let mut pixels = Vec::with_capacity(row_bytes * surface.height() as usize);
    surface
        .with_data(|data| {
            for row in data.chunks(stride) {
                pixels.extend_from_slice(&row[..row_bytes]);
            }
        })
        .expect("nothing else holds the image's data");
    pixels
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hint::{Chip, Hint};

    fn hints(n: usize) -> Vec<Hint> {
        (0..n)
            .map(|i| Hint {
                label: format!("Action {i}"),
                keys: vec!["◆".to_owned(), i.to_string()],
            })
            .collect()
    }

    fn chip(name: &str, active: bool) -> Chip {
        Chip {
            name: name.into(),
            active,
        }
    }

    fn group(heading: Heading, hints: Vec<Hint>) -> Group {
        Group { heading, hints }
    }

    /// A Popup with no Breadcrumb listing `groups`.
    fn model(groups: Vec<Group>) -> Model {
        Model {
            breadcrumb: Vec::new(),
            groups,
        }
    }

    /// A Popup with no Breadcrumb listing one group of `n` Actions.
    fn actions(n: usize) -> Model {
        model(vec![group(Heading::Actions, hints(n))])
    }

    #[test]
    fn a_hint_renders_to_a_visible_frame() {
        let frame = render(&actions(1));

        assert!(
            frame.width > 0 && frame.height > 0,
            "{}x{}",
            frame.width,
            frame.height
        );
        assert_eq!(
            frame.pixels.len(),
            (frame.width * frame.height * 4) as usize
        );
    }

    #[test]
    fn the_frame_grows_with_the_rows() {
        let heights: Vec<u32> = [1, 2, 5].map(|n| render(&actions(n)).height).into();

        assert!(
            heights[0] < heights[1] && heights[1] < heights[2],
            "{heights:?}"
        );
    }

    #[test]
    fn the_header_sits_above_the_groups() {
        let groups = vec![group(Heading::Actions, hints(3))];
        let bare = render(&Model {
            breadcrumb: Vec::new(),
            groups: groups.clone(),
        });
        let headed = render(&Model {
            breadcrumb: vec![chip("a", false), chip("b", true)],
            groups,
        });

        assert_eq!(headed.width, bare.width, "a short header keeps the width");
        assert!(
            headed.height > bare.height,
            "{} vs {}",
            headed.height,
            bare.height
        );
        // Below the top padding, the bare frame's rows reappear at the
        // bottom of the headed one, pushed down by the header.
        let row = bare.width as usize * 4;
        let below_padding = PADDING as usize * row;
        assert!(
            headed.pixels.ends_with(&bare.pixels[below_padding..]),
            "the groups are drawn below the header, unchanged"
        );
    }

    /// A Popup with no Breadcrumb listing one Action labelled `label`, on
    /// `keys`.
    fn one_action(label: &str, keys: &[&str]) -> Model {
        actions_labelled(&[label], keys)
    }

    /// A Popup with no Breadcrumb listing one Action per label, all on
    /// `keys`.
    fn actions_labelled(labels: &[&str], keys: &[&str]) -> Model {
        let hints = labels
            .iter()
            .map(|label| Hint {
                label: (*label).to_owned(),
                keys: keys.iter().map(|key| (*key).to_owned()).collect(),
            })
            .collect();
        model(vec![group(Heading::Actions, hints)])
    }

    #[test]
    fn a_very_long_label_clamps_the_frame_to_the_max_width() {
        let label = "Open the terminal ".repeat(20);

        let frame = render(&one_action(&label, &["◆", "T"]));

        assert_eq!(frame.width, MAX_WIDTH as u32);
    }

    #[test]
    fn a_short_submap_is_narrower_than_a_long_one() {
        let short = render(&actions_labelled(&["Copy", "Paste"], &["C"])).width;
        let long = render(&actions_labelled(
            &["Copy", "Move the focused window to the next monitor"],
            &["C"],
        ))
        .width;

        assert!(short < long, "{short} vs {long}");
    }

    /// The `n` rightmost columns of each of `frame`'s rows.
    fn right_columns(frame: &Frame, n: usize) -> Vec<&[u8]> {
        let row = frame.width as usize * 4;
        frame
            .pixels
            .chunks(row)
            .map(|pixels| &pixels[row - n * 4..])
            .collect()
    }

    #[test]
    fn an_ellipsised_label_leaves_the_keycaps_whole() {
        let keys = ["◆", "⇧", "Return"];
        let short = render(&one_action("Terminal", &keys));
        let long = render(&one_action(&"Open the terminal ".repeat(20), &keys));

        // The keycaps, their gap to the label and the padding, which hold
        // nothing of the label even in the short row.
        let scratch = cairo::ImageSurface::create(cairo::Format::ARgb32, 1, 1).unwrap();
        let cr = cairo::Context::new(&scratch).unwrap();
        let font = pango::FontDescription::from_string(KEYCAP_FONT);
        let caps = Keycaps::new(keys.iter().map(|key| layout(&cr, key, &font)).collect());
        let columns = (PADDING + caps.width() + COLUMN_GAP) as usize;
        assert_eq!(short.height, long.height);
        assert!(
            right_columns(&short, columns) == right_columns(&long, columns),
            "the keycaps are drawn the same next to a short and a long label"
        );
    }

    #[test]
    fn keycaps_wider_than_the_max_width_are_not_cut() {
        let keys = ["Print"; 40];
        let labelled = render(&one_action("Shot", &keys));
        let unlabelled = render(&one_action("", &keys));

        assert!(labelled.width > MAX_WIDTH as u32, "{}", labelled.width);
        assert!(
            labelled.pixels == unlabelled.pixels,
            "a label with no room beside the keycaps is not drawn over them"
        );
    }

    #[test]
    fn enclosing_chips_too_wide_for_the_max_width_shorten_to_an_ellipsis() {
        // A label long enough to clamp both Popups to the same width.
        let groups = || {
            vec![group(
                Heading::Actions,
                vec![Hint {
                    label: "Resize the focused window ".repeat(20),
                    keys: vec!["H".to_owned()],
                }],
            )]
        };
        let long_name = "a deeply nested Submap ".repeat(3);
        let nested = render(&Model {
            breadcrumb: vec![
                chip(&long_name, false),
                chip(&long_name, false),
                chip("resize", true),
            ],
            groups: groups(),
        });
        let shortened = render(&Model {
            breadcrumb: vec![chip(CHIP_ELLIPSIS, false), chip("resize", true)],
            groups: groups(),
        });

        assert_eq!(nested.width, MAX_WIDTH as u32);
        assert!(
            nested.pixels == shortened.pixels,
            "the enclosing chips are drawn as a single …"
        );
    }

    #[test]
    fn each_group_adds_a_heading() {
        let one_group = render(&actions(2)).height;
        let two_groups = render(&model(vec![
            group(Heading::Actions, hints(1)),
            group(Heading::Exit, hints(1)),
        ]))
        .height;

        assert!(one_group < two_groups, "{one_group} vs {two_groups}");
    }
}
