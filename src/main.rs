mod backend;
mod config;
mod core;
mod daemon;
mod hint;
mod popup;
mod render;
#[cfg(test)]
mod testing;

use std::os::unix::fs::FileTypeExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use backend::Connection;
use backend::hyprland::Sockets;
use popup::WaylandPopup;

fn main() -> ExitCode {
    let path = match config_path(std::env::args_os().skip(1)) {
        Ok(path) => path,
        Err(message) => {
            eprintln!("wm-which-key: {message}\nusage: wm-which-key [--config <path>]");
            return ExitCode::FAILURE;
        }
    };
    let config = match &path {
        Some(path) => match config::load(path) {
            Ok(config) => config,
            Err(e) => {
                eprintln!("wm-which-key: {}: {e}", path.display());
                return ExitCode::FAILURE;
            }
        },
        None => config::Config::default(),
    };
    let backend = match backend::detect(
        config.general.backend,
        |name| std::env::var_os(name),
        is_socket,
    ) {
        Ok(backend) => backend,
        Err(e) => {
            eprintln!("wm-which-key: {e}");
            return ExitCode::FAILURE;
        }
    };
    let connection = match backend {
        config::Backend::Hyprland => match Sockets::from_env() {
            Ok(sockets) => Connection::Hyprland(sockets),
            Err(missing) => {
                eprintln!(
                    "wm-which-key: {} is not set; is Hyprland running?",
                    missing.var
                );
                return ExitCode::FAILURE;
            }
        },
        config::Backend::Umbriel => {
            match backend::umbriel::socket_path(|name| std::env::var_os(name)) {
                Some(socket) => Connection::Umbriel(socket),
                None => {
                    eprintln!(
                        "wm-which-key: UMBRIEL_SOCKET is not set, nor are XDG_RUNTIME_DIR and \
                         WAYLAND_DISPLAY; is Umbriel running?"
                    );
                    return ExitCode::FAILURE;
                }
            }
        }
    };
    let mut popup =
        match WaylandPopup::connect(config.general.anchor, config.general.margin, config.theme) {
            Ok(popup) => popup,
            Err(e) => {
                eprintln!("wm-which-key: could not set up the Popup on Wayland: {e}");
                return ExitCode::FAILURE;
            }
        };
    match daemon::run(
        connection,
        config.general,
        config.overrides,
        &mut popup,
        &mut std::io::stderr(),
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("wm-which-key: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Whether a Unix socket is at `path`.
fn is_socket(path: &Path) -> bool {
    path.metadata()
        .is_ok_and(|metadata| metadata.file_type().is_socket())
}

/// The `config.toml` to read: the one `--config <path>` names, else the
/// one in the user's config directory, if it is known.
fn config_path(
    mut args: impl Iterator<Item = std::ffi::OsString>,
) -> Result<Option<PathBuf>, String> {
    let Some(arg) = args.next() else {
        return Ok(config::default_path(|name| std::env::var_os(name)));
    };
    if arg != "--config" {
        return Err(format!("unexpected argument {}", arg.to_string_lossy()));
    }
    let path = args.next().ok_or("--config needs a path")?;
    if let Some(extra) = args.next() {
        return Err(format!("unexpected argument {}", extra.to_string_lossy()));
    }
    Ok(Some(path.into()))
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
