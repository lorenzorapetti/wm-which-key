fn main() {
    println!("Hello, world!");
}

#[cfg(test)]
mod tests {
    use pangocairo::{cairo, pango};

    #[test]
    fn lays_out_text_on_a_cairo_image_surface() {
        let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, 200, 50).unwrap();
        let cr = cairo::Context::new(&surface).unwrap();

        let layout = pangocairo::functions::create_layout(&cr);
        layout.set_font_description(Some(&pango::FontDescription::from_string("Sans 12")));
        layout.set_text("Hello");
        pangocairo::functions::show_layout(&cr, &layout);

        let (width, height) = layout.pixel_size();
        assert!(width > 0 && height > 0, "empty layout: {width}x{height}");
    }
}
