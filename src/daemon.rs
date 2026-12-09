//! The daemon's main loop: a calloop event loop fed by the backend thread.

use std::io::{self, Write};
use std::time::Duration;

use calloop::channel::{self, Event};
use calloop::timer::{TimeoutAction, Timer};
use calloop::{EventLoop, LoopHandle};

use crate::backend::{BackendEvent, Connection};
use crate::config::{General, Overrides};
use crate::core::{Core, Effect, Tick};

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
/// `general` asks: shown `delay_ms` after a Submap is entered, its Hints
/// corrected by `overrides`. It also writes a line to `log` for every
/// Submap change, followed by the active Submap's Binds, read from memory,
/// and a line for every warning.
pub fn run(
    connection: Connection,
    general: General,
    overrides: Overrides,
    surface: &mut impl Surface,
    log: &mut impl Write,
) -> io::Result<()> {
    let (tx, rx) = channel::channel();
    let backend = connection.spawn(tx)?;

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
        core: Core::new(general).with_overrides(overrides),
        handle: event_loop.handle(),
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
    /// The event loop, to schedule shows on.
    handle: LoopHandle<'a, Self>,
    error: Option<io::Error>,
}

impl<'a, W: Write, S: Surface> State<'a, W, S> {
    fn handle(&mut self, event: BackendEvent) {
        if let Some(effect) = self.core.handle(&event) {
            self.apply(effect);
        }
        for warning in self.core.take_warnings() {
            if let Err(e) = writeln!(self.log, "warning: {warning}") {
                self.error.get_or_insert(e);
            }
        }
        if let BackendEvent::SubmapStackChanged(stack) = event {
            self.log_stack(&stack);
        }
    }

    /// Carries out `effect`: a scheduled show here, the rest on the surface.
    fn apply(&mut self, effect: Effect) {
        match effect {
            Effect::ScheduleShow { after, tick } => self.schedule(after, tick),
            effect => self.surface.apply(effect),
        }
    }

    /// Hands `tick` back to the core once `after` has passed.
    fn schedule(&mut self, after: Duration, tick: Tick) {
        let inserted = self.handle.insert_source(
            Timer::from_duration(after),
            move |_, _, state: &mut Self| {
                if let Some(effect) = state.core.tick(tick) {
                    state.apply(effect);
                }
                TimeoutAction::Drop
            },
        );
        if let Err(e) = inserted {
            self.error.get_or_insert(e.error.into());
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
    use std::time::Duration;

    use super::*;
    use crate::hint::{Chip, Model};
    use crate::testing::{FakeHyprland, FakeUmbriel, RecordedSurface, binds_json, hypr_bind};

    #[test]
    fn logs_each_submap_change_and_returns_when_the_socket_closes() {
        let hyprland =
            FakeHyprland::start("default", &["submap>>resize", "submap>>resize", "submap>>"]);
        let mut log = Vec::new();

        run(
            Connection::Hyprland(hyprland.sockets()),
            General::default(),
            Overrides::default(),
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
            Connection::Hyprland(hyprland.sockets()),
            General::default(),
            Overrides::default(),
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
            Connection::Hyprland(hyprland.sockets()),
            delayed(0),
            Overrides::default(),
            &mut surface,
            &mut Vec::new(),
        )
        .expect("clean exit on close");

        assert_eq!(
            surface.effects,
            [shown("resize"), Effect::Hide, shown("layout")]
        );
    }

    #[test]
    fn the_popup_shows_once_the_delay_has_passed() {
        let hyprland = FakeHyprland::start_open_for(
            Duration::from_millis(500),
            "default",
            &["submap>>resize"],
        );
        let mut surface = RecordedSurface::default();

        run(
            Connection::Hyprland(hyprland.sockets()),
            delayed(20),
            Overrides::default(),
            &mut surface,
            &mut Vec::new(),
        )
        .expect("clean exit on close");

        assert_eq!(surface.effects, [shown("resize")]);
    }

    #[test]
    fn leaving_before_the_delay_shows_nothing() {
        let hyprland = FakeHyprland::start_open_for(
            Duration::from_millis(300),
            "default",
            &["submap>>resize", "submap>>"],
        );
        let mut surface = RecordedSurface::default();

        run(
            Connection::Hyprland(hyprland.sockets()),
            delayed(100),
            Overrides::default(),
            &mut surface,
            &mut Vec::new(),
        )
        .expect("clean exit on close");

        assert_eq!(surface.effects, []);
    }

    #[test]
    fn an_umbriel_popup_shows_the_breadcrumb_before_any_binds() {
        let umbriel = FakeUmbriel::start(&[
            r#"{"event":"submap","data":null}"#,
            r#"{"event":"submap","data":"launch"}"#,
            r#"{"event":"submap","data":"web"}"#,
            r#"{"event":"submap","data":"launch"}"#,
            r#"{"event":"submap","data":null}"#,
        ]);
        let mut surface = RecordedSurface::default();

        run(
            Connection::Umbriel(umbriel.socket()),
            delayed(0),
            Overrides::default(),
            &mut surface,
            &mut Vec::new(),
        )
        .expect("clean exit on close");

        assert_eq!(
            surface.effects,
            [
                shown_in(&["launch"]),
                shown_in(&["launch", "web"]),
                shown_in(&["launch"]),
                Effect::Hide,
            ]
        );
    }

    /// The Popup shown with the Breadcrumb `stack`, the last Submap
    /// active, and no Hints.
    fn shown_in(stack: &[&str]) -> Effect {
        Effect::Show {
            model: Model {
                breadcrumb: stack
                    .iter()
                    .enumerate()
                    .map(|(i, name)| Chip {
                        name: (*name).into(),
                        active: i == stack.len() - 1,
                    })
                    .collect(),
                groups: Vec::new(),
            },
            output: None,
        }
    }

    /// The default settings, with the Popup shown `ms` after a Submap is
    /// entered.
    fn delayed(ms: u64) -> General {
        General {
            delay_ms: ms,
            ..General::default()
        }
    }

    /// The Popup shown in the single Submap `name`, with no Hints.
    fn shown(name: &str) -> Effect {
        Effect::Show {
            model: Model {
                breadcrumb: vec![Chip {
                    name: name.into(),
                    active: true,
                }],
                groups: Vec::new(),
            },
            output: None,
        }
    }
}
