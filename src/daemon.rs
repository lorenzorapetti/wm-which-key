//! The daemon's main loop: a calloop event loop fed by the backend thread.

use std::io::{self, Write};

use calloop::channel::{self, Event};
use calloop::{EventLoop, LoopHandle};

use crate::backend::{self, BackendEvent, hyprland::Sockets};
use crate::config::General;
use crate::core::{Core, Effect};

/// Where the Popup is drawn.
pub trait Surface {
    /// Registers what the surface needs to hear from on the daemon's event
    /// loop. Called once, before the loop runs.
    fn attach<D>(&mut self, handle: &LoopHandle<'_, D>) -> io::Result<()>;

    /// Carries out one of the core's effects.
    fn apply(&mut self, effect: Effect);
}

/// Runs the daemon until the compositor's event socket closes, showing and
/// hiding the Popup on `surface` as Submaps are entered and left, as
/// `general` asks. It also writes a line to `log` for every Submap
/// change, followed by the active Submap's Binds, read from memory.
pub fn run(
    sockets: Sockets,
    general: General,
    surface: &mut impl Surface,
    log: &mut impl Write,
) -> io::Result<()> {
    let (tx, rx) = channel::channel();
    let backend = backend::hyprland::spawn(sockets, tx)?;

    let mut event_loop = EventLoop::<State<_, _>>::try_new()?;
    let signal = event_loop.get_signal();
    event_loop
        .handle()
        .insert_source(rx, move |event, _, state| match event {
            Event::Msg(event) => state.handle(event),
            // The backend ends when the event socket closes. The daemon
            // follows it out rather than reconnecting.
            Event::Closed => signal.stop(),
        })
        .map_err(|e| e.error)?;

    surface.attach(&event_loop.handle())?;

    let mut state = State {
        log,
        surface,
        core: Core::new(general),
        error: None,
    };
    event_loop.run(None, &mut state, |_| {})?;
    // The channel only closes once the thread has dropped its sender.
    let _ = backend.join();
    state.error.map_or(Ok(()), Err)
}

struct State<'a, W, S> {
    log: &'a mut W,
    surface: &'a mut S,
    core: Core,
    error: Option<io::Error>,
}

impl<W: Write, S: Surface> State<'_, W, S> {
    fn handle(&mut self, event: BackendEvent) {
        if let Some(effect) = self.core.handle(&event) {
            self.surface.apply(effect);
        }
        if let BackendEvent::SubmapStackChanged(stack) = event {
            self.log_stack(&stack);
        }
    }

    fn log_stack(&mut self, stack: &[String]) {
        if let Err(e) = self.write_stack(stack) {
            self.error.get_or_insert(e);
        }
    }

    fn write_stack(&mut self, stack: &[String]) -> io::Result<()> {
        let Some(active) = stack.last() else {
            return writeln!(self.log, "submap: (default)");
        };
        writeln!(self.log, "submap: {active}")?;
        for group in self.core.groups() {
            writeln!(self.log, "  {}", group.heading.text())?;
            for hint in &group.hints {
                writeln!(self.log, "    {}  {}", hint.keys.join(" "), hint.label)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hint::{Chip, Model};
    use crate::testing::{FakeHyprland, RecordedSurface, binds_json, hypr_bind};

    #[test]
    fn logs_each_submap_change_and_returns_when_the_socket_closes() {
        let hyprland =
            FakeHyprland::start("default", &["submap>>resize", "submap>>resize", "submap>>"]);
        let mut log = Vec::new();

        run(
            hyprland.sockets(),
            General::default(),
            &mut RecordedSurface::default(),
            &mut log,
        )
        .expect("clean exit on close");

        assert_eq!(
            String::from_utf8(log).unwrap(),
            "submap: (default)\nsubmap: resize\nsubmap: (default)\n"
        );
    }

    #[test]
    fn entering_a_submap_logs_its_effective_binds() {
        let json = binds_json(&[
            hypr_bind("", false, 64, "RETURN", 0, "Terminal"),
            hypr_bind("resize", false, 0, "LEFT", 0, "Resize Left"),
            hypr_bind("resize", false, 4, "", 36, ""),
            hypr_bind("layout", false, 0, "H", 0, "Horizontal"),
            hypr_bind("", true, 65, "Q", 0, "Kill"),
        ]);
        let hyprland =
            FakeHyprland::start_with_binds(&json, "default", &["submap>>resize", "submap>>"]);
        let mut log = Vec::new();

        run(
            hyprland.sockets(),
            General::default(),
            &mut RecordedSurface::default(),
            &mut log,
        )
        .expect("clean exit on close");

        assert_eq!(
            String::from_utf8(log).unwrap(),
            "submap: (default)\n\
             submap: resize\n\
             \x20 Actions\n\
             \x20   ◆ ⇧ Q  Kill\n\
             \x20   LEFT  Resize Left\n\
             \x20   ⌃ code:36  exec_cmd\n\
             submap: (default)\n"
        );
    }

    #[test]
    fn the_popup_follows_the_submap_in_and_out() {
        let hyprland = FakeHyprland::start(
            "default",
            &[
                "submap>>resize",
                "submap>>resize",
                "submap>>",
                "submap>>layout",
            ],
        );
        let mut surface = RecordedSurface::default();

        run(
            hyprland.sockets(),
            General::default(),
            &mut surface,
            &mut Vec::new(),
        )
        .expect("clean exit on close");

        let shown = |name: &str| {
            Effect::Show(Model {
                breadcrumb: vec![Chip {
                    name: name.into(),
                    active: true,
                }],
                groups: Vec::new(),
            })
        };
        assert_eq!(
            surface.effects,
            [shown("resize"), Effect::Hide, shown("layout")]
        );
    }
}
