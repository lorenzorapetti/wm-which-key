//! Draws the Popup's content into pixels, away from any Wayland surface.

use pangocairo::{cairo, pango};

use crate::hint::{Group, Heading};

/// The text's font.
const FONT: &str = "Sans 11";
/// The group headings' font, smaller than the text's.
const HEADING_FONT: &str = "Sans Bold 8";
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

/// Draws the background and each group: a small uppercase heading, then
/// one row per Hint, the label on the left and its keycaps right-aligned,
/// into a frame just big enough to hold them.
pub fn render(groups: &[Group]) -> Frame {
    let lines = lay_out(groups);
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
    let content_width = rows_width.max(headings_width);
    let content_height: i32 = lines.iter().map(|line| line.gap_above + line.height).sum();
    let width = content_width + 2 * PADDING;
    let height = content_height + 2 * PADDING;

    let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, width, height)
        .expect("cairo allocates the Popup's image");
    {
        let cr = cairo::Context::new(&surface).expect("cairo draws on its own image");
        BACKGROUND.set_on(&cr);
        cr.paint().expect("cairo paints its own image");

        let mut y = PADDING;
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

/// Lays out each group's heading and its Hints' labels and keys, in order.
fn lay_out(groups: &[Group]) -> Vec<Line> {
    // Layouts only need a context for its font options; a 1x1 image is
    // enough to measure on, and they draw on any other context later.
    let scratch = cairo::ImageSurface::create(cairo::Format::ARgb32, 1, 1)
        .expect("cairo allocates a 1x1 image");
    let cr = cairo::Context::new(&scratch).expect("cairo draws on its own image");
    let font = pango::FontDescription::from_string(FONT);
    let heading_font = pango::FontDescription::from_string(HEADING_FONT);
    let keycap_font = pango::FontDescription::from_string(KEYCAP_FONT);
    let text = |text: &str, font: &pango::FontDescription| {
        let layout = pangocairo::functions::create_layout(&cr);
        layout.set_font_description(Some(font));
        layout.set_text(text);
        layout
    };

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

/// Adds a rectangle with corners rounded by `KEYCAP_RADIUS` to the path.
fn rounded_rectangle(cr: &cairo::Context, x: f64, y: f64, width: f64, height: f64) {
    use std::f64::consts::{FRAC_PI_2, PI};
    let r = KEYCAP_RADIUS.min(width / 2.0).min(height / 2.0);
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
    use crate::hint::Hint;

    fn hints(n: usize) -> Vec<Hint> {
        (0..n)
            .map(|i| Hint {
                label: format!("Action {i}"),
                keys: vec!["◆".to_owned(), i.to_string()],
            })
            .collect()
    }

    fn group(heading: Heading, hints: Vec<Hint>) -> Group {
        Group { heading, hints }
    }

    /// One group of `n` Actions.
    fn actions(n: usize) -> Vec<Group> {
        vec![group(Heading::Actions, hints(n))]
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
    fn each_group_adds_a_heading() {
        let one_group = render(&actions(2)).height;
        let two_groups = render(&[
            group(Heading::Actions, hints(1)),
            group(Heading::Exit, hints(1)),
        ])
        .height;

        assert!(one_group < two_groups, "{one_group} vs {two_groups}");
    }
}
