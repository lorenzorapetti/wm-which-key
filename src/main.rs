mod backend;
mod daemon;
#[cfg(test)]
mod testing;

use std::process::ExitCode;

use backend::hyprland::Sockets;

fn main() -> ExitCode {
    let sockets = match Sockets::from_env() {
        Ok(sockets) => sockets,
        Err(missing) => {
            eprintln!(
                "wm-which-key: {} is not set; is Hyprland running?",
                missing.var
            );
            return ExitCode::FAILURE;
        }
    };
    match daemon::run(sockets, &mut std::io::stderr()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("wm-which-key: {e}");
            ExitCode::FAILURE
        }
    }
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
