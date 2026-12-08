//! The daemon's main loop: a calloop event loop fed by the backend thread.

use std::io::{self, Write};

use calloop::EventLoop;
use calloop::channel::{self, Event};

use crate::backend::{self, BackendEvent, Bind, hyprland::Sockets};

/// Runs the daemon until the compositor's event socket closes, writing a
/// line to `log` for every Submap change, followed by the active Submap's
/// Binds, read from memory.
pub fn run(sockets: Sockets, log: &mut impl Write) -> io::Result<()> {
    let (tx, rx) = channel::channel();
    let backend = backend::hyprland::spawn(sockets, tx)?;

    let mut event_loop = EventLoop::<State<_>>::try_new()?;
    let signal = event_loop.get_signal();
    event_loop
        .handle()
        .insert_source(rx, move |event, _, state| match event {
            Event::Msg(BackendEvent::SubmapStackChanged(stack)) => state.log_stack(&stack),
            Event::Msg(BackendEvent::BindsChanged(binds)) => state.binds = binds,
            // The backend ends when the event socket closes. The daemon
            // follows it out rather than reconnecting.
            Event::Closed => signal.stop(),
        })
        .map_err(|e| e.error)?;

    let mut state = State {
        log,
        binds: Vec::new(),
        error: None,
    };
    event_loop.run(None, &mut state, |_| {})?;
    // The channel only closes once the thread has dropped its sender.
    let _ = backend.join();
    state.error.map_or(Ok(()), Err)
}

struct State<'a, W> {
    log: &'a mut W,
    /// The latest effective Binds of every Submap.
    binds: Vec<Bind>,
    error: Option<io::Error>,
}

impl<W: Write> State<'_, W> {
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
        for bind in self.binds.iter().filter(|bind| &bind.submap == active) {
            let label = bind.description.as_deref().unwrap_or(&bind.action);
            writeln!(self.log, "  {}  {label}", combination(bind))?;
        }
        Ok(())
    }
}

/// The Bind's key combination in config notation, such as `SUPER+SHIFT+Q`.
fn combination(bind: &Bind) -> String {
    bind.modifiers
        .iter()
        .map(|modifier| modifier.name())
        .chain([bind.key.as_str()])
        .collect::<Vec<_>>()
        .join("+")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{FakeHyprland, binds_json, hypr_bind};

    #[test]
    fn logs_each_submap_change_and_returns_when_the_socket_closes() {
        let hyprland =
            FakeHyprland::start("default", &["submap>>resize", "submap>>resize", "submap>>"]);
        let mut log = Vec::new();

        run(hyprland.sockets(), &mut log).expect("clean exit on close");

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

        run(hyprland.sockets(), &mut log).expect("clean exit on close");

        assert_eq!(
            String::from_utf8(log).unwrap(),
            "submap: (default)\n\
             submap: resize\n\
             \x20 LEFT  Resize Left\n\
             \x20 CTRL+code:36  HL.Dispatcher(exec_cmd)\n\
             \x20 SUPER+SHIFT+Q  Kill\n\
             submap: (default)\n"
        );
    }
}
