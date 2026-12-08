//! Draws the Popup's content into pixels, away from any Wayland surface.

use pangocairo::{cairo, pango};

use crate::hint::Hint;

/// The text's font.
const FONT: &str = "Sans 11";
/// The space between the Popup's edge and its rows, in pixels.
const PADDING: i32 = 12;
/// The space between two rows.
const ROW_GAP: i32 = 4;
/// The least space between a label and its keys.
const COLUMN_GAP: i32 = 24;
/// The Popup's fill: Catppuccin Mocha base.
const BACKGROUND: Rgb = Rgb(0x1e, 0x1e, 0x2e);
/// The labels' colour: Catppuccin Mocha text.
const LABEL: Rgb = Rgb(0xcd, 0xd6, 0xf4);
/// The keys' colour: Catppuccin Mocha blue.
const KEYS: Rgb = Rgb(0x89, 0xb4, 0xfa);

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

/// Draws the background and one row per Hint, the label on the left and
/// its keys on the right, into a frame just big enough to hold them.
pub fn render(hints: &[Hint]) -> Frame {
    let rows = lay_out(hints);
    let label_width = rows.iter().map(|row| row.label_width).max().unwrap_or(0);
    let keys_width = rows.iter().map(|row| row.keys_width).max().unwrap_or(0);
    let content_width = if rows.is_empty() {
        0
    } else {
        label_width + COLUMN_GAP + keys_width
    };
    let rows_height: i32 =
        rows.iter().map(|row| row.height).sum::<i32>() + ROW_GAP * (rows.len() as i32 - 1).max(0);
    let width = content_width + 2 * PADDING;
    let height = rows_height + 2 * PADDING;

    let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, width, height)
        .expect("cairo allocates the Popup's image");
    {
        let cr = cairo::Context::new(&surface).expect("cairo draws on its own image");
        BACKGROUND.set_on(&cr);
        cr.paint().expect("cairo paints its own image");

        let mut y = PADDING;
        for row in &rows {
            cr.move_to(f64::from(PADDING), f64::from(y));
            LABEL.set_on(&cr);
            pangocairo::functions::show_layout(&cr, &row.label);
            cr.move_to(f64::from(width - PADDING - row.keys_width), f64::from(y));
            KEYS.set_on(&cr);
            pangocairo::functions::show_layout(&cr, &row.keys);
            y += row.height + ROW_GAP;
        }
    }
    surface.flush();

    Frame {
        width: width as u32,
        height: height as u32,
        pixels: packed_pixels(&surface),
    }
}

/// One Hint's text, laid out but not yet placed.
struct Row {
    label: pango::Layout,
    keys: pango::Layout,
    /// The label's width in pixels.
    label_width: i32,
    /// The keys' width in pixels.
    keys_width: i32,
    /// The taller of the two, in pixels.
    height: i32,
}

/// Lays out each Hint's label and keys in the Popup's font.
fn lay_out(hints: &[Hint]) -> Vec<Row> {
    // Layouts only need a context for its font options; a 1x1 image is
    // enough to measure on, and they draw on any other context later.
    let scratch = cairo::ImageSurface::create(cairo::Format::ARgb32, 1, 1)
        .expect("cairo allocates a 1x1 image");
    let cr = cairo::Context::new(&scratch).expect("cairo draws on its own image");
    let font = pango::FontDescription::from_string(FONT);
    let text = |text: &str| {
        let layout = pangocairo::functions::create_layout(&cr);
        layout.set_font_description(Some(&font));
        layout.set_text(text);
        layout
    };
    hints
        .iter()
        .map(|hint| {
            let label = text(&hint.label);
            let keys = text(&hint.keys);
            let (label_width, label_height) = label.pixel_size();
            let (keys_width, keys_height) = keys.pixel_size();
            Row {
                label,
                keys,
                label_width,
                keys_width,
                height: label_height.max(keys_height),
            }
        })
        .collect()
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

    fn hints(n: usize) -> Vec<Hint> {
        (0..n)
            .map(|i| Hint {
                label: format!("Action {i}"),
                keys: format!("SUPER+{i}"),
            })
            .collect()
    }

    #[test]
    fn a_hint_renders_to_a_visible_frame() {
        let frame = render(&hints(1));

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
        let heights: Vec<u32> = [1, 2, 5].map(|n| render(&hints(n)).height).into();

        assert!(
            heights[0] < heights[1] && heights[1] < heights[2],
            "{heights:?}"
        );
    }
}
