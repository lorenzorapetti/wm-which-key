//! Draws the Popup's content into pixels, away from any Wayland surface.

use pangocairo::{cairo, pango};

use crate::config::{Colour, Theme};
use crate::hint::{Chip, Group, Heading, Model};

/// The mark after the label of a Hint that enters a Submap.
const ENTERS_MARK: &str = " ▸";
/// The extra space between a heading's letters, in Pango units: a
/// pixel, at the default size, spreading the small uppercase out.
const HEADING_TRACKING: i32 = pango::SCALE;
/// The space between a chip's text and its left and right edges.
const CHIP_PADDING_X: i32 = 7;
/// The space between a chip's text and its top and bottom edges.
const CHIP_PADDING_Y: i32 = 3;
/// The space between a chip and the separator on either side of it.
const CHIP_GAP: i32 = 4;
/// The chip that stands for the enclosing Submaps cut from an overlong
/// Breadcrumb.
const CHIP_ELLIPSIS: &str = "…";
/// What joins two chips.
const CHIP_SEPARATOR: &str = "›";
/// The space between a keycap's text and its left and right edges.
const KEYCAP_PADDING_X: i32 = 5;
/// The space between a keycap's text and its top and bottom edges.
const KEYCAP_PADDING_Y: i32 = 1;

/// The Popup's pixels, sized to its content.
#[derive(Debug)]
pub struct Frame {
    /// The width in logical pixels.
    pub width: u32,
    /// The height in logical pixels.
    pub height: u32,
    /// The width in buffer pixels: the logical width times the scale,
    /// rounded.
    pub buffer_width: u32,
    /// The height in buffer pixels: the logical height times the scale,
    /// rounded.
    pub buffer_height: u32,
    /// How many Hints were cut to fit the available height, counted in
    /// the `… N more` row.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "the row shows the count; only tests read it back")
    )]
    pub hidden: usize,
    /// Rows of `buffer_width` pixels with no padding between them, each pixel
    /// premultiplied ARGB in native byte order: `wl_shm`'s `Argb8888` on
    /// a little-endian machine.
    pub pixels: Vec<u8>,
}

/// Draws the background, the Breadcrumb as a header of chips, then each
/// group: a small uppercase heading, then one row per Hint, the label on
/// the left and its keycaps right-aligned, into a frame just big enough to
/// hold them, between the theme's `min_width` and `max_width` wide. Labels too long
/// for the maximum are ellipsised, and so is the Breadcrumb from the left;
/// keycaps are never cut, so the widest ones may push past it.
///
/// Given an `available_height`, the rows that would make the frame taller
/// collapse into a dim `… N more` row below the last that fits.
///
/// The layout is in logical pixels, the same at any `scale`; the pixels
/// are drawn `scale` times larger, into a buffer of the logical size
/// times `scale`, rounded.
pub fn render(model: &Model, theme: &Theme, available_height: Option<u32>, scale: f64) -> Frame {
    // Layouts only need a context for its font options; a 1x1 image is
    // enough to measure on, and they draw on any other context later.
    let scratch = cairo::ImageSurface::create(cairo::Format::ARgb32, 1, 1)
        .expect("cairo allocates a 1x1 image");
    let scratch = cairo::Context::new(&scratch).expect("cairo draws on its own image");
    // Hinted metrics snap glyph advances to whole logical pixels, which
    // the scale then magnifies; unhinted, text keeps its width at any
    // scale.
    let mut options = cairo::FontOptions::new().expect("cairo allocates font options");
    options.set_hint_metrics(cairo::HintMetrics::Off);
    scratch.set_font_options(&options);
    let fonts = Fonts::new(theme);
    // The border, then the inset, between the edge and the content.
    let inset = px(theme.border_width) + px(theme.padding);
    let mut header = Header::new(&scratch, &fonts.breadcrumb, &model.breadcrumb);
    let mut lines = lay_out(&scratch, theme, &fonts, &model.groups);
    // The header, then a section's gap before the first group, if any.
    let header_height = match &header {
        Some(header) if !lines.is_empty() => header.height + px(theme.breadcrumb_gap),
        Some(header) => header.height,
        None => 0,
    };
    let hidden = available_height.map_or(0, |available| {
        let available = i32::try_from(available).unwrap_or(i32::MAX);
        cut(
            &scratch,
            &fonts.text,
            theme.dim_color,
            px(theme.row_gap),
            &mut lines,
            available - 2 * inset - header_height,
        )
    });
    let rows = lines.iter().filter_map(|line| line.keys.as_ref());
    let label_width = lines
        .iter()
        .filter(|line| line.keys.is_some())
        .map(|line| line.label_width)
        .max();
    let keys_width = rows.map(Keycaps::width).max();
    let rows_width = match (label_width, keys_width) {
        (Some(label), Some(keys)) => label + px(theme.label_gap) + keys,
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
    let content_width = ((natural_width + 2 * inset)
        // Not `clamp`, which panics when the minimum is above the maximum;
        // the minimum wins then.
        .min(px(theme.max_width))
        .max(px(theme.min_width))
        - 2 * inset)
        .max(keys_width.unwrap_or(0));
    for line in &mut lines {
        line.fit(content_width, px(theme.label_gap));
    }
    if let Some(header) = &mut header {
        header.fit(&scratch, content_width);
    }
    let lines_height = height_of(&lines);
    let content_height = header_height + lines_height;
    let width = content_width + 2 * inset;
    let height = content_height + 2 * inset;

    let scaled = |length: i32| (f64::from(length) * scale).round() as i32;
    let (buffer_width, buffer_height) = (scaled(width), scaled(height));
    let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, buffer_width, buffer_height)
        .expect("cairo allocates the Popup's image");
    {
        let cr = cairo::Context::new(&surface).expect("cairo draws on its own image");
        // Each axis by its own ratio, so the logical box fills the rounded
        // buffer exactly.
        cr.scale(
            f64::from(buffer_width) / f64::from(width),
            f64::from(buffer_height) / f64::from(height),
        );
        draw_box(&cr, theme, width, height);

        if let Some(header) = &header {
            header.draw(&cr, theme, inset, inset);
        }
        let mut y = inset + header_height;
        for line in &lines {
            y += line.gap_above;
            let label_y = y + (line.height - line.label_height) / 2;
            cr.move_to(f64::from(inset), f64::from(label_y));
            set_colour(&cr, line.colour);
            pangocairo::functions::show_layout(&cr, &line.label);
            if let Some(keys) = &line.keys {
                let keys_y = y + (line.height - keys.height) / 2;
                keys.draw(&cr, theme, width - inset - keys.width(), keys_y);
            }
            y += line.height;
        }
    }
    surface.flush();

    Frame {
        width: width as u32,
        height: height as u32,
        buffer_width: buffer_width as u32,
        buffer_height: buffer_height as u32,
        hidden,
        pixels: packed_pixels(&surface),
    }
}

/// Draws the Popup's box, `width` by `height` pixels: its border, then its
/// background inside it, both with the theme's rounded corners. The
/// corners outside stay transparent.
fn draw_box(cr: &cairo::Context, theme: &Theme, width: i32, height: i32) {
    let (width, height) = (f64::from(width), f64::from(height));
    let radius = f64::from(theme.border_radius);
    let border = f64::from(theme.border_width);
    // Each fill replaces what is under it, so a translucent background
    // doesn't show the border through.
    cr.set_operator(cairo::Operator::Source);
    if border > 0.0 {
        rounded_rectangle(cr, 0.0, 0.0, width, height, radius);
        set_colour(cr, theme.border_color);
        cr.fill().expect("cairo fills on its own image");
    }
    rounded_rectangle(
        cr,
        border,
        border,
        (width - 2.0 * border).max(0.0),
        (height - 2.0 * border).max(0.0),
        (radius - border).max(0.0),
    );
    set_colour(cr, theme.background);
    cr.fill().expect("cairo fills on its own image");
    cr.set_operator(cairo::Operator::Over);
}

/// Makes `colour` the source `cr` draws with.
fn set_colour(cr: &cairo::Context, colour: Colour) {
    let channel = |c: u8| f64::from(c) / 255.0;
    cr.set_source_rgba(
        channel(colour.r),
        channel(colour.g),
        channel(colour.b),
        channel(colour.a),
    );
}

/// `length` logical pixels as a drawing coordinate.
fn px(length: u32) -> i32 {
    i32::try_from(length).unwrap_or(i32::MAX)
}

/// The Popup's fonts, from the theme's family names and sizes. Pango
/// hands the families to fontconfig, which resolves aliases such as
/// `sans-serif` and falls back for missing glyphs.
struct Fonts {
    /// Labels and the `… N more` row.
    text: pango::FontDescription,
    /// The Breadcrumb chips.
    breadcrumb: pango::FontDescription,
    /// The group headings.
    heading: pango::FontDescription,
    /// The keycaps.
    keycap: pango::FontDescription,
}

impl Fonts {
    /// The fonts `theme` names: its families at its sizes.
    fn new(theme: &Theme) -> Self {
        Self {
            text: font(&theme.font_family, theme.font_size, pango::Weight::Normal),
            breadcrumb: font(
                &theme.font_family,
                theme.breadcrumb_font_size,
                pango::Weight::Normal,
            ),
            heading: font(&theme.font_family, theme.heading_size, pango::Weight::Bold),
            keycap: font(
                &theme.keycap_font_family,
                theme.keycap_font_size,
                pango::Weight::Normal,
            ),
        }
    }
}

/// The font of `family`, a family name or a comma-separated list of them,
/// at `size` points and `weight`.
fn font(family: &str, size: f64, weight: pango::Weight) -> pango::FontDescription {
    let mut font = pango::FontDescription::new();
    font.set_family(family);
    font.set_size((size * f64::from(pango::SCALE)).round() as i32);
    font.set_weight(weight);
    font
}

/// One line of the Popup, laid out but not yet placed: a heading, or a
/// Hint's row.
struct Line {
    /// The heading, or the Hint's label.
    label: pango::Layout,
    colour: Colour,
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
    /// Ellipsises the label at its end if the line, with `label_gap` pixels
    /// between the label and the keycaps, is wider than `width` pixels. The
    /// keycaps are never cut.
    fn fit(&mut self, width: i32, label_gap: i32) {
        let keys = self
            .keys
            .as_ref()
            .map_or(0, |keys| keys.width() + label_gap);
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
/// in `fonts` and spaced as `theme` says, measuring on `cr`.
fn lay_out(cr: &cairo::Context, theme: &Theme, fonts: &Fonts, groups: &[Group]) -> Vec<Line> {
    let text = |text: &str, font: &pango::FontDescription| layout(cr, text, font);

    let mut lines = Vec::new();
    for (i, group) in groups.iter().enumerate() {
        let heading = text(&group.heading.text().to_uppercase(), &fonts.heading);
        let tracking = pango::AttrList::new();
        tracking.insert(pango::AttrInt::new_letter_spacing(HEADING_TRACKING));
        heading.set_attributes(Some(&tracking));
        let (label_width, height) = heading.pixel_size();
        lines.push(Line {
            label: heading,
            colour: theme.heading_color,
            keys: None,
            label_width,
            label_height: height,
            height,
            gap_above: if i == 0 { 0 } else { px(theme.section_gap) },
        });
        let (colour, mark) = match group.heading {
            Heading::Submaps => (theme.submap_color, ENTERS_MARK),
            Heading::Actions => (theme.foreground, ""),
            Heading::Exit => (theme.exit_color, ""),
        };
        for hint in &group.hints {
            let label = text(&format!("{}{mark}", hint.label), &fonts.text);
            let keys = Keycaps::new(
                hint.keys
                    .iter()
                    .map(|keycap| text(keycap, &fonts.keycap))
                    .collect(),
                px(theme.keycap_gap),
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
                gap_above: px(theme.row_gap),
            });
        }
    }
    lines
}

/// The height of `lines` stacked with their gaps, in pixels.
fn height_of(lines: &[Line]) -> i32 {
    lines.iter().map(|line| line.gap_above + line.height).sum()
}

/// Cuts the lines that make `lines` taller than `room` pixels, replacing
/// them with a `… N more` row in `font` and `colour`, laid out on `cr`
/// `row_gap` pixels below the last row kept, and returns N, the number of
/// Hints cut. A heading left with no row under it is cut too.
fn cut(
    cr: &cairo::Context,
    font: &pango::FontDescription,
    colour: Colour,
    row_gap: i32,
    lines: &mut Vec<Line>,
    room: i32,
) -> usize {
    if height_of(lines) <= room {
        return 0;
    }
    // The count's digits don't change the row's height.
    let more_height = row_gap + layout(cr, "… 0 more", font).pixel_size().1;
    let mut kept = 0;
    let mut used = 0;
    for line in lines.iter() {
        used += line.gap_above + line.height;
        if used + more_height > room {
            break;
        }
        kept += 1;
    }
    while kept > 0 && lines[kept - 1].keys.is_none() {
        kept -= 1;
    }
    let hidden = lines[kept..]
        .iter()
        .filter(|line| line.keys.is_some())
        .count();
    lines.truncate(kept);
    let label = layout(cr, &format!("… {hidden} more"), font);
    let (label_width, label_height) = label.pixel_size();
    lines.push(Line {
        label,
        colour,
        keys: None,
        label_width,
        label_height,
        height: label_height,
        gap_above: if kept == 0 { 0 } else { row_gap },
    });
    hidden
}

/// `text` laid out in `font`, measured on `cr`.
fn layout(cr: &cairo::Context, text: &str, font: &pango::FontDescription) -> pango::Layout {
    let layout = pangocairo::functions::create_layout(cr);
    layout.set_font_description(Some(font));
    layout.set_text(text);
    layout
}

/// `name` with its first letter upper-cased, as a Breadcrumb chip shows
/// a Submap's name.
fn capitalise(name: &str) -> String {
    let mut chars = name.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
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
    /// How far below the chips' top their text's layouts start, in pixels.
    text_top: f64,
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
    /// The header for `breadcrumb`, laid out in `font` on `cr`, or none
    /// for an empty one.
    fn new(
        cr: &cairo::Context,
        font: &pango::FontDescription,
        breadcrumb: &[Chip],
    ) -> Option<Self> {
        if breadcrumb.is_empty() {
            return None;
        }
        let font = font.clone();
        let chips: Vec<_> = breadcrumb
            .iter()
            .map(|chip| ChipLayout::new(cr, &font, &capitalise(&chip.name), chip.active))
            .collect();
        let text_height = chips.iter().map(|chip| chip.text.pixel_size().1).max();
        let separator = layout(cr, CHIP_SEPARATOR, &font);
        let height = text_height.unwrap_or(0) + 2 * CHIP_PADDING_Y;
        Some(Self {
            text_top: Self::text_top(cr, &font, height),
            chips,
            font,
            separator_width: separator.pixel_size().0 + 2 * CHIP_GAP,
            separator,
            height,
        })
    }

    /// How far below the top of chips `height` pixels tall their text's
    /// layouts in `font` start, measured on `cr`, so that the font's
    /// cap height, from the top of a capital `H` down to the baseline, is
    /// centred in them, with descenders hanging below. The chips' names
    /// start with a capital, so centring the x-height would leave them
    /// high, the capital and ascenders rising above the middle; centring
    /// the layouts' logical boxes would leave them low, as they hold the
    /// font's full ascent; and centring the text's ink would leave them
    /// high, as descenders are light and outweighed by the letters'
    /// bodies.
    fn text_top(cr: &cairo::Context, font: &pango::FontDescription, height: i32) -> f64 {
        // Unrounded, as a fractional scale shows a fraction of a pixel:
        // `cr` measures with unhinted metrics.
        let cap_height = layout(cr, "H", font).extents().0;
        let pixels = |units: i32| f64::from(units) / f64::from(pango::SCALE);
        (f64::from(height) - pixels(cap_height.height())) / 2.0 - pixels(cap_height.y())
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

    /// Draws the chips left to right from `x`, their tops at `y`: the
    /// active one as a pill in `theme`'s Breadcrumb colours, the enclosing
    /// ones and the separators as dim text.
    fn draw(&self, cr: &cairo::Context, theme: &Theme, x: i32, y: i32) {
        // One top for every chip's text and the separators, so they share
        // a baseline.
        let text_top = f64::from(y) + self.text_top;
        let mut x = x;
        for (i, chip) in self.chips.iter().enumerate() {
            if i > 0 {
                cr.move_to(f64::from(x + CHIP_GAP), text_top);
                set_colour(cr, theme.dim_color);
                pangocairo::functions::show_layout(cr, &self.separator);
                x += self.separator_width;
            }
            let text_colour = if chip.active {
                // A pill: the radius is clamped to half the height.
                rounded_rectangle(
                    cr,
                    f64::from(x),
                    f64::from(y),
                    f64::from(chip.width),
                    f64::from(self.height),
                    f64::from(self.height),
                );
                set_colour(cr, theme.breadcrumb_active_bg);
                cr.fill().expect("cairo fills on its own image");
                theme.breadcrumb_active_fg
            } else {
                theme.dim_color
            };

            let text_width = chip.text.pixel_size().0;
            cr.move_to(f64::from(x + (chip.width - text_width) / 2), text_top);
            set_colour(cr, text_colour);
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
    /// The space between two caps, in pixels.
    gap: i32,
}

impl Keycaps {
    /// Caps for `texts`, each laid out in the keycap font, `gap` pixels
    /// apart.
    fn new(texts: Vec<pango::Layout>, gap: i32) -> Self {
        let text_height = texts.iter().map(|text| text.pixel_size().1).max();
        let height = text_height.unwrap_or(0) + 2 * KEYCAP_PADDING_Y;
        let caps = texts
            .into_iter()
            .map(|text| {
                let width = (text.pixel_size().0 + 2 * KEYCAP_PADDING_X).max(height);
                (text, width)
            })
            .collect();
        Self { caps, height, gap }
    }

    /// The caps' width with the gaps between them, in pixels.
    fn width(&self) -> i32 {
        let caps: i32 = self.caps.iter().map(|(_, width)| width).sum();
        let gaps = self.caps.len().saturating_sub(1) as i32 * self.gap;
        caps + gaps
    }

    /// Draws the caps left to right from `x`, their tops at `y`, in
    /// `theme`'s keycap colours.
    fn draw(&self, cr: &cairo::Context, theme: &Theme, x: i32, y: i32) {
        let mut x = x;
        for (text, width) in &self.caps {
            // Half a pixel in, so the 1-pixel border lands on whole pixels.
            rounded_rectangle(
                cr,
                f64::from(x) + 0.5,
                f64::from(y) + 0.5,
                f64::from(*width - 1),
                f64::from(self.height - 1),
                f64::from(theme.keycap_radius),
            );
            set_colour(cr, theme.keycap_bg);
            cr.fill_preserve().expect("cairo fills on its own image");
            set_colour(cr, theme.keycap_border);
            cr.set_line_width(1.0);
            cr.stroke().expect("cairo strokes on its own image");

            let (text_width, text_height) = text.pixel_size();
            cr.move_to(
                f64::from(x + (width - text_width) / 2),
                f64::from(y + (self.height - text_height) / 2),
            );
            set_colour(cr, theme.keycap_fg);
            pangocairo::functions::show_layout(cr, text);
            x += width + self.gap;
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
    #[test]
    fn chips_capitalise_the_submaps_names() {
        assert_eq!(
            ["resize", "Launch", "élan", ""].map(super::capitalise),
            ["Resize", "Launch", "Élan", ""]
        );
    }

    use super::*;
    use crate::hint::{Chip, Hint};

    /// The default theme's space between the frame's edge and its content.
    fn inset() -> i32 {
        let theme = Theme::default();
        px(theme.border_width) + px(theme.padding)
    }

    /// `model` rendered with no height cap.
    fn uncapped(model: &Model) -> Frame {
        render(model, &Theme::default(), None, 1.0)
    }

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
        let frame = uncapped(&actions(1));

        assert!(
            frame.width > 0 && frame.height > 0,
            "{}x{}",
            frame.width,
            frame.height
        );
        assert_eq!(
            frame.pixels.len(),
            (frame.buffer_width * frame.buffer_height * 4) as usize
        );
    }

    #[test]
    fn a_fractional_scale_renders_the_logical_size_scaled_and_rounded() {
        let model = Model {
            breadcrumb: vec![chip("apps", false), chip("launch", true)],
            groups: vec![group(Heading::Actions, hints(3))],
        };
        let unscaled = render(&model, &Theme::default(), None, 1.0);

        let scaled = render(&model, &Theme::default(), None, 1.5);

        assert_eq!(
            (scaled.width, scaled.height),
            (unscaled.width, unscaled.height),
            "the logical size does not depend on the scale"
        );
        let times_1_5 = |length: u32| (f64::from(length) * 1.5).round() as u32;
        assert_eq!(
            (scaled.buffer_width, scaled.buffer_height),
            (times_1_5(unscaled.width), times_1_5(unscaled.height))
        );
        assert_eq!(
            scaled.pixels.len(),
            (scaled.buffer_width * scaled.buffer_height * 4) as usize
        );
    }

    /// The rows of `frame` holding the default theme's active chip fill,
    /// and among them those with the chip's text on it, first to last.
    fn pill_and_text_rows(frame: &Frame) -> ((usize, usize), (usize, usize)) {
        let theme = Theme::default();
        let width = frame.buffer_width as usize;
        let pixel = |x: usize, y: usize| {
            let i = (y * width + x) * 4;
            (frame.pixels[i + 2], frame.pixels[i + 1], frame.pixels[i])
        };
        let fill = theme.breadcrumb_active_bg;
        let fill = (fill.r, fill.g, fill.b);
        let rows = frame.buffer_height as usize;
        let pill: Vec<usize> = (0..rows)
            .filter(|&y| (0..width).any(|x| pixel(x, y) == fill))
            .collect();
        let (top, bottom) = (pill[0], pill[pill.len() - 1]);
        // Inside the pill's straight sides, clear of its rounded ends.
        let middle = (top + bottom) / 2;
        let columns: Vec<usize> = (0..width).filter(|&x| pixel(x, middle) == fill).collect();
        let ends = bottom - top;
        let inside = columns[0] + ends / 2..columns[columns.len() - 1] - ends / 2;
        let text: Vec<usize> = pill
            .iter()
            .copied()
            .filter(|&y| inside.clone().any(|x| pixel(x, y) != fill))
            .collect();
        ((top, bottom), (text[0], text[text.len() - 1]))
    }

    #[test]
    fn the_cap_height_is_centred_in_the_active_chips_pill_at_any_scale() {
        // Capital `H`s span the cap height and nothing else.
        let model = Model {
            breadcrumb: vec![chip("HHHHHHHH", true)],
            groups: vec![group(Heading::Actions, hints(1))],
        };
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let frame = render(&model, &Theme::default(), None, scale);

            let ((top, bottom), (text_top, text_bottom)) = pill_and_text_rows(&frame);

            let (above, below) = (text_top - top, bottom - text_bottom);
            assert!(
                above.abs_diff(below) <= 1,
                "at {scale}x, {above} rows above the cap height and {below} below"
            );
        }
    }

    #[test]
    fn the_frame_grows_with_the_rows() {
        let heights: Vec<u32> = [1, 2, 5].map(|n| uncapped(&actions(n)).height).into();

        assert!(
            heights[0] < heights[1] && heights[1] < heights[2],
            "{heights:?}"
        );
    }

    #[test]
    fn the_header_sits_above_the_groups() {
        let groups = vec![group(Heading::Actions, hints(3))];
        let bare = uncapped(&Model {
            breadcrumb: Vec::new(),
            groups: groups.clone(),
        });
        let headed = uncapped(&Model {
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
        let row = bare.buffer_width as usize * 4;
        let below_padding = inset() as usize * row;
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

        let frame = uncapped(&one_action(&label, &["◆", "T"]));

        assert_eq!(frame.width, Theme::default().max_width);
    }

    #[test]
    fn a_short_submap_is_narrower_than_a_long_one() {
        let short = uncapped(&actions_labelled(&["Copy", "Paste"], &["C"])).width;
        let long = uncapped(&actions_labelled(
            &["Copy", "Move the focused window to the next monitor"],
            &["C"],
        ))
        .width;

        assert!(short < long, "{short} vs {long}");
    }

    /// The `n` rightmost columns of each of `frame`'s rows.
    fn right_columns(frame: &Frame, n: usize) -> Vec<&[u8]> {
        let row = frame.buffer_width as usize * 4;
        frame
            .pixels
            .chunks(row)
            .map(|pixels| &pixels[row - n * 4..])
            .collect()
    }

    #[test]
    fn an_ellipsised_label_leaves_the_keycaps_whole() {
        let keys = ["◆", "⇧", "Return"];
        let short = uncapped(&one_action("Terminal", &keys));
        let long = uncapped(&one_action(&"Open the terminal ".repeat(20), &keys));

        // The keycaps, their gap to the label and the padding, which hold
        // nothing of the label even in the short row.
        let scratch = cairo::ImageSurface::create(cairo::Format::ARgb32, 1, 1).unwrap();
        let cr = cairo::Context::new(&scratch).unwrap();
        let theme = Theme::default();
        let font = Fonts::new(&theme).keycap;
        let caps = Keycaps::new(
            keys.iter().map(|key| layout(&cr, key, &font)).collect(),
            px(theme.keycap_gap),
        );
        let columns = (inset() + caps.width() + px(theme.label_gap)) as usize;
        assert_eq!(short.height, long.height);
        assert!(
            right_columns(&short, columns) == right_columns(&long, columns),
            "the keycaps are drawn the same next to a short and a long label"
        );
    }

    #[test]
    fn keycaps_wider_than_the_max_width_are_not_cut() {
        let keys = ["Print"; 40];
        let labelled = uncapped(&one_action("Shot", &keys));
        let unlabelled = uncapped(&one_action("", &keys));

        assert!(
            labelled.width > Theme::default().max_width,
            "{}",
            labelled.width
        );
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
        let nested = uncapped(&Model {
            breadcrumb: vec![
                chip(&long_name, false),
                chip(&long_name, false),
                chip("resize", true),
            ],
            groups: groups(),
        });
        let shortened = uncapped(&Model {
            breadcrumb: vec![chip(CHIP_ELLIPSIS, false), chip("resize", true)],
            groups: groups(),
        });

        assert_eq!(nested.width, Theme::default().max_width);
        assert!(
            nested.pixels == shortened.pixels,
            "the enclosing chips are drawn as a single …"
        );
    }

    /// A Popup with no Breadcrumb listing one group of `n` Actions that
    /// all look alike, so that any `n` of them make the same rows.
    fn alike_actions(n: usize) -> Model {
        actions_labelled(&vec!["Action"; n], &["◆", "A"])
    }

    #[test]
    fn hints_beyond_the_available_height_collapse_into_a_more_row() {
        let available = 300;

        let frame = render(&alike_actions(40), &Theme::default(), Some(available), 1.0);

        assert!(frame.height <= available, "{}", frame.height);
        assert!(frame.hidden > 0, "40 rows do not fit in {available} pixels");
        // The rows shown are the first ones, uncut: the Popup of just
        // those rows draws the same pixels above its bottom padding.
        let shown = uncapped(&alike_actions(40 - frame.hidden));
        assert_eq!(shown.width, frame.width);
        let above_padding =
            (shown.height as usize - inset() as usize) * shown.buffer_width as usize * 4;
        assert!(
            frame.pixels[..above_padding] == shown.pixels[..above_padding],
            "the first {} rows are drawn as without a cap",
            40 - frame.hidden
        );
        // One more row would not have fitted above the `… N more` row.
        let more_row = frame.height - shown.height;
        let one_more = uncapped(&alike_actions(41 - frame.hidden));
        assert!(
            one_more.height + more_row > available,
            "{} + {more_row}",
            one_more.height
        );
    }

    #[test]
    fn a_headed_popup_never_overflows_the_available_height() {
        let model = Model {
            breadcrumb: vec![chip("apps", false), chip("launch", true)],
            groups: vec![
                group(Heading::Submaps, hints(10)),
                group(Heading::Actions, hints(10)),
                group(Heading::Exit, hints(10)),
            ],
        };
        let uncapped = uncapped(&model);

        for available in (120..uncapped.height).step_by(7) {
            let frame = render(&model, &Theme::default(), Some(available), 1.0);

            assert!(frame.height <= available, "{} > {available}", frame.height);
            assert!(
                (1..=30).contains(&frame.hidden),
                "{} of 30 Hints hidden in {available} pixels",
                frame.hidden
            );
        }
        let roomy = render(&model, &Theme::default(), Some(uncapped.height), 1.0);
        assert_eq!(roomy.hidden, 0);
        assert!(
            roomy.pixels == uncapped.pixels,
            "a Popup that fits is uncut"
        );
    }

    #[test]
    fn a_larger_font_size_gives_a_larger_frame() {
        let model = Model {
            breadcrumb: vec![chip("apps", false), chip("launch", true)],
            groups: vec![group(Heading::Actions, hints(3))],
        };
        let small = render(&model, &Theme::default(), None, 1.0);
        let large = render(
            &model,
            &Theme {
                font_size: 16.0,
                ..Theme::default()
            },
            None,
            1.0,
        );

        assert!(
            large.width > small.width && large.height > small.height,
            "{}x{} vs {}x{}",
            large.width,
            large.height,
            small.width,
            small.height
        );
    }

    #[test]
    fn padding_surrounds_the_content_on_every_side() {
        let model = Model {
            breadcrumb: vec![chip("apps", false), chip("launch", true)],
            groups: vec![group(Heading::Actions, hints(3))],
        };
        let theme = |padding| Theme {
            padding,
            ..Theme::default()
        };
        let snug = render(&model, &theme(12), None, 1.0);
        let roomy = render(&model, &theme(30), None, 1.0);

        assert_eq!(
            (roomy.width, roomy.height),
            (snug.width + 36, snug.height + 36)
        );
    }

    #[test]
    fn the_theme_sets_the_width_bounds() {
        let theme = Theme {
            min_width: 400,
            max_width: 700,
            ..Theme::default()
        };
        let short = render(&one_action("Copy", &["C"]), &theme, None, 1.0);
        let long = render(
            &one_action(&"Open the terminal ".repeat(20), &["◆", "T"]),
            &theme,
            None,
            1.0,
        );

        assert_eq!((short.width, long.width), (400, 700));
    }

    #[test]
    fn the_border_sits_outside_the_padding() {
        let model = actions(3);
        let theme = |border_width| Theme {
            border_width,
            ..Theme::default()
        };
        let borderless = render(&model, &theme(0), None, 1.0);
        let bordered = render(&model, &theme(5), None, 1.0);

        assert_eq!(
            (bordered.width, bordered.height),
            (borderless.width + 10, borderless.height + 10)
        );
    }

    #[test]
    fn the_theme_sets_the_spacing() {
        // Two groups of two Hints, each on two keycaps.
        let model = model(vec![
            group(Heading::Actions, hints(2)),
            group(Heading::Exit, hints(2)),
        ]);
        let base = uncapped(&model);
        let size = |theme: Theme| {
            let frame = render(&model, &theme, None, 1.0);
            (frame.width - base.width, frame.height - base.height)
        };
        let default = Theme::default();

        // A row gap above each of the four rows.
        let rows = size(Theme {
            row_gap: default.row_gap + 5,
            ..Theme::default()
        });
        // A section gap above the second group's heading.
        let sections = size(Theme {
            section_gap: default.section_gap + 5,
            ..Theme::default()
        });
        // A label gap between each label and its keycaps.
        let labels = size(Theme {
            label_gap: default.label_gap + 5,
            ..Theme::default()
        });
        // A keycap gap between a row's two keycaps.
        let keycaps = size(Theme {
            keycap_gap: default.keycap_gap + 5,
            ..Theme::default()
        });

        assert_eq!(
            [rows, sections, labels, keycaps],
            [(0, 20), (0, 5), (5, 0), (5, 0)]
        );
    }

    #[test]
    fn the_theme_sets_the_space_below_the_breadcrumb() {
        let model = Model {
            breadcrumb: vec![chip("resize", true)],
            groups: vec![
                group(Heading::Actions, hints(2)),
                group(Heading::Exit, hints(2)),
            ],
        };
        let height = |theme: Theme| render(&model, &theme, None, 1.0).height;
        let default = Theme::default();

        // Only below the Breadcrumb, not between the two groups.
        let taller = height(Theme {
            breadcrumb_gap: default.breadcrumb_gap + 5,
            ..Theme::default()
        });

        assert_eq!(taller - height(default), 5);
    }

    #[test]
    fn the_box_is_drawn_in_the_theme_colours() {
        let theme = Theme {
            border_width: 4,
            border_radius: 8,
            border_color: Colour {
                r: 0xff,
                g: 0,
                b: 0,
                a: 0xff,
            },
            background: Colour {
                r: 0,
                g: 0,
                b: 0xff,
                a: 0x80,
            },
            ..Theme::default()
        };
        let frame = render(&actions(1), &theme, None, 1.0);
        // Premultiplied ARGB, little-endian: blue, green, red, alpha.
        let pixel = |x: u32, y: u32| {
            let at = ((y * frame.buffer_width + x) * 4) as usize;
            <[u8; 4]>::try_from(&frame.pixels[at..at + 4]).unwrap()
        };
        let middle = frame.height / 2;

        assert_eq!(pixel(0, 0), [0, 0, 0, 0], "the corner is rounded off");
        assert_eq!(pixel(0, middle), [0, 0, 0xff, 0xff], "the border");
        assert_eq!(pixel(3, middle), [0, 0, 0xff, 0xff], "the border");
        assert_eq!(
            pixel(4, middle),
            [0x80, 0, 0, 0x80],
            "the translucent background, not blended over the border"
        );
    }

    #[test]
    fn each_group_adds_a_heading() {
        let one_group = uncapped(&actions(2)).height;
        let two_groups = uncapped(&model(vec![
            group(Heading::Actions, hints(1)),
            group(Heading::Exit, hints(1)),
        ]))
        .height;

        assert!(one_group < two_groups, "{one_group} vs {two_groups}");
    }
}
