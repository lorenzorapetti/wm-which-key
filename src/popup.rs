//! The Popup's Wayland surface: an SCTK layer surface on the overlay layer
//! that never takes keyboard focus. It exists only while the Popup is
//! shown.

use std::cell::RefCell;
use std::io;
use std::rc::Rc;

use calloop::LoopHandle;
use smithay_client_toolkit::compositor::{CompositorHandler, CompositorState};
use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::reexports::calloop_wayland_source::WaylandSource;
use smithay_client_toolkit::reexports::client::globals::{BindError, registry_queue_init};
use smithay_client_toolkit::reexports::client::protocol::{wl_output, wl_shm, wl_surface};
use smithay_client_toolkit::reexports::client::{Connection, QueueHandle};
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::shell::WaylandSurface as _;
use smithay_client_toolkit::shell::wlr_layer::{
    Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
    LayerSurfaceConfigure,
};
use smithay_client_toolkit::shm::slot::SlotPool;
use smithay_client_toolkit::shm::{Shm, ShmHandler};
use smithay_client_toolkit::{delegate_dispatch2, delegate_registry, registry_handlers};

use crate::core::Effect;
use crate::daemon::Surface;

/// The Popup's size in logical pixels, until it is sized by its content.
const SIZE: (u32, u32) = (320, 200);
/// The gap between the Popup and the anchored edges of the output.
const MARGIN: i32 = 12;
/// The Popup's fill: Catppuccin Mocha base, as ARGB.
const BACKGROUND: u32 = 0xff1e1e2e;
/// The layer surface's namespace, for compositor rules.
const NAMESPACE: &str = "wm-which-key";

/// The Popup on a Wayland compositor with the wlr layer shell.
pub struct WaylandPopup {
    state: Rc<RefCell<WaylandState>>,
    /// Held until `attach` hands it to the event loop.
    source: Option<WaylandSource<WaylandState>>,
}

impl WaylandPopup {
    /// Connects to the compositor named by the environment and binds the
    /// globals the Popup needs.
    pub fn connect() -> io::Result<Self> {
        let conn = Connection::connect_to_env().map_err(io::Error::other)?;
        let (globals, queue) = registry_queue_init(&conn).map_err(io::Error::other)?;
        let qh = queue.handle();
        fn bind_error(global: &'static str) -> impl Fn(BindError) -> io::Error {
            move |e| io::Error::other(format!("the compositor lacks {global}: {e}"))
        }
        let compositor =
            CompositorState::bind(&globals, &qh).map_err(bind_error("wl_compositor"))?;
        let layer_shell = LayerShell::bind(&globals, &qh).map_err(bind_error("wlr layer shell"))?;
        let shm = Shm::bind(&globals, &qh).map_err(bind_error("wl_shm"))?;
        let (width, height) = SIZE;
        let pool = SlotPool::new((width * height * 4) as usize, &shm).map_err(io::Error::other)?;

        let state = WaylandState {
            registry: RegistryState::new(&globals),
            outputs: OutputState::new(&globals, &qh),
            compositor,
            layer_shell,
            shm,
            pool,
            qh,
            layer: None,
        };
        Ok(Self {
            state: Rc::new(RefCell::new(state)),
            source: Some(WaylandSource::new(conn, queue)),
        })
    }
}

impl Surface for WaylandPopup {
    fn attach<D>(&mut self, handle: &LoopHandle<'_, D>) -> io::Result<()> {
        let source = self
            .source
            .take()
            .expect("the Popup is attached to one event loop only");
        let state = Rc::clone(&self.state);
        handle
            .insert_source(source, move |_, queue, _| {
                queue.dispatch_pending(&mut *state.borrow_mut())
            })
            .map_err(|e| e.error)?;
        Ok(())
    }

    fn apply(&mut self, effect: Effect) {
        let mut state = self.state.borrow_mut();
        match effect {
            Effect::Show => state.show(),
            Effect::Hide => state.hide(),
        }
    }
}

/// The Wayland state, which the event queue dispatches into.
struct WaylandState {
    registry: RegistryState,
    outputs: OutputState,
    compositor: CompositorState,
    layer_shell: LayerShell,
    shm: Shm,
    pool: SlotPool,
    qh: QueueHandle<WaylandState>,
    /// The layer surface, while the Popup is shown.
    layer: Option<LayerSurface>,
}

impl WaylandState {
    /// Creates the layer surface and makes the initial commit. It is drawn
    /// once the compositor configures it.
    fn show(&mut self) {
        if self.layer.is_some() {
            return;
        }
        let surface = self.compositor.create_surface(&self.qh);
        // No output: the compositor chooses one.
        let layer = self.layer_shell.create_layer_surface(
            &self.qh,
            surface,
            Layer::Overlay,
            Some(NAMESPACE),
            None,
        );
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer.set_anchor(Anchor::TOP | Anchor::RIGHT);
        // Margins on edges that are not anchored are ignored.
        layer.set_margin(MARGIN, MARGIN, MARGIN, MARGIN);
        layer.set_size(SIZE.0, SIZE.1);
        layer.commit();
        self.layer = Some(layer);
    }

    /// Destroys the layer surface, which unmaps it.
    fn hide(&mut self) {
        self.layer = None;
    }

    /// Fills the layer surface with the background at `width` x `height`.
    fn draw(&mut self, width: u32, height: u32) {
        let Some(layer) = &self.layer else { return };
        let (width, height) = (width as i32, height as i32);
        let buffer = self
            .pool
            .create_buffer(width, height, width * 4, wl_shm::Format::Argb8888);
        let (buffer, canvas) = match buffer {
            Ok(buffer) => buffer,
            Err(e) => {
                eprintln!("wm-which-key: could not allocate the Popup buffer: {e}");
                return;
            }
        };
        let pixel = BACKGROUND.to_le_bytes();
        for chunk in canvas.as_chunks_mut::<4>().0 {
            *chunk = pixel;
        }
        let surface = layer.wl_surface();
        surface.damage_buffer(0, 0, width, height);
        if let Err(e) = buffer.attach_to(surface) {
            eprintln!("wm-which-key: could not attach the Popup buffer: {e}");
            return;
        }
        layer.commit();
    }
}

impl LayerShellHandler for WaylandState {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        // The compositor took the surface away, for instance with its
        // output. It comes back on the next show.
        if self.layer.as_ref() == Some(layer) {
            self.layer = None;
        }
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _: u32,
    ) {
        if self.layer.as_ref() != Some(layer) {
            return;
        }
        // Zero means the compositor leaves the size to us.
        let (width, height) = match configure.new_size {
            (0, _) | (_, 0) => SIZE,
            size => size,
        };
        self.draw(width, height);
    }
}

impl CompositorHandler for WaylandState {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: i32,
    ) {
    }

    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }

    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {}

    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for WaylandState {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }

    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}

    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}

    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl ShmHandler for WaylandState {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for WaylandState {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState];
}

delegate_registry!(WaylandState);
delegate_dispatch2!(WaylandState);
