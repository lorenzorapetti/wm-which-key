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
use crate::hint::Model;
use crate::render::{self, Frame};

/// The shm pool's first size in bytes, room for a 320x200 frame. It grows
/// to fit larger frames.
const POOL_SIZE: usize = 320 * 200 * 4;
/// The output's corner the Popup sits in.
const ANCHOR: Anchor = Anchor::BOTTOM.union(Anchor::RIGHT);
/// The gap between the Popup and the anchored edges of the output.
const MARGIN: i32 = 12;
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
        let pool = SlotPool::new(POOL_SIZE, &shm).map_err(io::Error::other)?;

        let state = WaylandState {
            registry: RegistryState::new(&globals),
            outputs: OutputState::new(&globals, &qh),
            compositor,
            layer_shell,
            shm,
            pool,
            qh,
            layer: None,
            configured: false,
            output: None,
            model: None,
            frame: None,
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
            Effect::Show(model) => state.show(&model),
            Effect::Hide => state.hide(),
            // The daemon keeps time; a scheduled show reaches the surface
            // as a Show once it is due.
            Effect::ScheduleShow { .. } => {}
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
    /// Whether the compositor has configured the layer surface, so that a
    /// buffer may be attached to it.
    configured: bool,
    /// The output the layer surface is on, once the compositor says.
    output: Option<wl_output::WlOutput>,
    /// What the Popup shows, rendered again when the room for it changes.
    model: Option<Model>,
    /// The latest content, drawn on every configure.
    frame: Option<Frame>,
}

impl WaylandState {
    /// Puts `model` on screen, creating the layer surface if there is
    /// none.
    fn show(&mut self, model: &Model) {
        self.model = Some(model.clone());
        if self.layer.is_none() {
            self.create_layer();
        }
        self.rerender();
    }

    /// Renders the model to fit the available height and sizes the layer
    /// surface to it. A configured surface is redrawn at once; a new one is
    /// drawn once the compositor configures it.
    fn rerender(&mut self) {
        let (Some(layer), Some(model)) = (&self.layer, &self.model) else {
            return;
        };
        let frame = render::render(model, self.available_height());
        layer.set_size(frame.width, frame.height);
        self.frame = Some(frame);
        if self.configured {
            self.draw();
        } else {
            layer.commit();
        }
    }

    /// The height the Popup may take: the logical height of the output the
    /// surface is on, less a margin at the top and the bottom, so that it
    /// keeps clear of both edges whichever corner it is anchored to. Until the compositor says which
    /// output that is, the smallest output's, so the Popup fits on any.
    /// None while no output's size is known.
    fn available_height(&self) -> Option<u32> {
        let height = |output: &wl_output::WlOutput| {
            let (_, height) = self.outputs.info(output)?.logical_size?;
            Some(height)
        };
        let height = match &self.output {
            Some(output) => height(output),
            None => self.outputs.outputs().filter_map(|o| height(&o)).min(),
        }?;
        u32::try_from(height - 2 * MARGIN).ok()
    }

    /// Creates the layer surface, unconfigured and not yet committed.
    fn create_layer(&mut self) {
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
        layer.set_anchor(ANCHOR);
        // Margins on edges that are not anchored are ignored.
        layer.set_margin(MARGIN, MARGIN, MARGIN, MARGIN);
        self.layer = Some(layer);
        self.configured = false;
        self.output = None;
    }

    /// Destroys the layer surface, which unmaps it.
    fn hide(&mut self) {
        self.layer = None;
        self.configured = false;
        self.output = None;
        self.model = None;
    }

    /// Copies the frame into a new shm buffer and commits it to the layer
    /// surface. The surface takes the frame's size.
    fn draw(&mut self) {
        let (Some(layer), Some(frame)) = (&self.layer, &self.frame) else {
            return;
        };
        let (width, height) = (frame.width as i32, frame.height as i32);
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
        canvas[..frame.pixels.len()].copy_from_slice(&frame.pixels);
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
            self.hide();
        }
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        layer: &LayerSurface,
        _: LayerSurfaceConfigure,
        _: u32,
    ) {
        if self.layer.as_ref() != Some(layer) {
            return;
        }
        // The Popup is anchored to one corner only, so the compositor
        // leaves its size to the content.
        self.configured = true;
        self.draw();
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
        surface: &wl_surface::WlSurface,
        output: &wl_output::WlOutput,
    ) {
        let ours = self
            .layer
            .as_ref()
            .is_some_and(|layer| layer.wl_surface() == surface);
        if ours && self.output.as_ref() != Some(output) {
            // The output may be shorter than the one the Popup was cut for.
            self.output = Some(output.clone());
            self.rerender();
        }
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

    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {
        // A new mode or scale changes the room for the Popup.
        self.rerender();
    }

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
