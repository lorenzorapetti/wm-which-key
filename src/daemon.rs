//! The daemon's main loop: a calloop event loop fed by the backend thread.

use std::io::{self, Write};

use calloop::EventLoop;
use calloop::channel::{self, Event};

use crate::backend::{self, BackendEvent, hyprland::Sockets};

/// Runs the daemon until the compositor's event socket closes, writing a
/// line to `log` for every Submap change.
pub fn run(sockets: Sockets, log: &mut impl Write) -> io::Result<()> {
    let (tx, rx) = channel::channel();
    let backend = backend::hyprland::spawn(sockets, tx)?;

    let mut event_loop = EventLoop::<State<_>>::try_new()?;
    let signal = event_loop.get_signal();
    event_loop
        .handle()
        .insert_source(rx, move |event, _, state| match event {
            Event::Msg(BackendEvent::SubmapStackChanged(stack)) => state.log_stack(&stack),
            // The backend ends when the event socket closes. The daemon
            // follows it out rather than reconnecting.
            Event::Closed => signal.stop(),
        })
        .map_err(|e| e.error)?;

    let mut state = State { log, error: None };
    event_loop.run(None, &mut state, |_| {})?;
    // The channel only closes once the thread has dropped its sender.
    let _ = backend.join();
    state.error.map_or(Ok(()), Err)
}

struct State<'a, W> {
    log: &'a mut W,
    error: Option<io::Error>,
}

impl<W: Write> State<'_, W> {
    fn log_stack(&mut self, stack: &[String]) {
        let active = stack.last().map_or("(default)", String::as_str);
        if let Err(e) = writeln!(self.log, "submap: {active}") {
            self.error.get_or_insert(e);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::FakeHyprland;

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
}
