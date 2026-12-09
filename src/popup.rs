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
    Anchor as Edges, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
    LayerSurfaceConfigure,
};
use smithay_client_toolkit::shm::slot::SlotPool;
use smithay_client_toolkit::shm::{Shm, ShmHandler};
use smithay_client_toolkit::{delegate_dispatch2, delegate_registry, registry_handlers};

use crate::config::{Anchor, Margin, Theme};
use crate::core::Effect;
use crate::daemon::Surface;
use crate::hint::Model;
use crate::render::{self, Frame};

/// The shm pool's first size in bytes, room for a 320x200 frame. It grows
/// to fit larger frames.
const POOL_SIZE: usize = 320 * 200 * 4;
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
    /// globals the Popup needs. The Popup will sit at `anchor`, `margin`
    /// away from the anchored edges, and look as `theme` says.
    pub fn connect(anchor: Anchor, margin: Margin, theme: Theme) -> io::Result<Self> {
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
            placement: Placement::new(anchor, margin),
            theme,
            layer: None,
            requested_output: None,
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
            Effect::Show { model, output } => state.show(&model, output.as_deref()),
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
    /// Where the layer surface sits on its output.
    placement: Placement,
    /// How the Popup looks.
    theme: Theme,
    /// The layer surface, while the Popup is shown.
    layer: Option<LayerSurface>,
    /// The connector name of the output the layer surface was asked for,
    /// if one was. A surface's output is fixed, so asking for another
    /// recreates it.
    requested_output: Option<String>,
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
    /// Puts `model` on screen on the output named `output`, creating the
    /// layer surface if there is none or it was made for another output.
    fn show(&mut self, model: &Model, output: Option<&str>) {
        self.model = Some(model.clone());
        if self.layer.is_some() && self.requested_output.as_deref() != output {
            self.destroy_layer();
        }
        if self.layer.is_none() {
            self.create_layer(output);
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
        let frame = render::render(model, &self.theme, self.available_height());
        layer.set_size(frame.width, frame.height);
        self.frame = Some(frame);
        if self.configured {
            self.draw();
        } else {
            layer.commit();
        }
    }

    /// The height the Popup may take on the output the surface is on, less
    /// the top and bottom margins. Until the compositor says which output that
    /// is, on the smallest output, so the Popup fits on any. None while no
    /// output's size is known.
    fn available_height(&self) -> Option<u32> {
        let height = |output: &wl_output::WlOutput| {
            let (_, height) = self.outputs.info(output)?.logical_size?;
            Some(height)
        };
        let height = match &self.output {
            Some(output) => height(output),
            None => self.outputs.outputs().filter_map(|o| height(&o)).min(),
        }?;
        self.placement.available_height(height)
    }

    /// The output whose `wl_output.name` is `name`, if there is one.
    fn output_named(&self, name: &str) -> Option<wl_output::WlOutput> {
        self.outputs.outputs().find(|output| {
            self.outputs
                .info(output)
                .and_then(|info| info.name)
                .as_deref()
                == Some(name)
        })
    }

    /// Creates the layer surface on the output named `output`,
    /// unconfigured and not yet committed. With no such output the
    /// compositor chooses one.
    fn create_layer(&mut self, output: Option<&str>) {
        let surface = self.compositor.create_surface(&self.qh);
        let on = output.and_then(|name| self.output_named(name));
        let layer = self.layer_shell.create_layer_surface(
            &self.qh,
            surface,
            Layer::Overlay,
            Some(NAMESPACE),
            on.as_ref(),
        );
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer.set_anchor(self.placement.edges());
        let [top, right, bottom, left] = self.placement.margins();
        layer.set_margin(top, right, bottom, left);
        self.layer = Some(layer);
        self.requested_output = output.map(str::to_owned);
        self.configured = false;
        // Known at once when chosen here, so the first frame fits it.
        self.output = on;
    }

    /// Destroys the layer surface, which unmaps it.
    fn destroy_layer(&mut self) {
        self.layer = None;
        self.requested_output = None;
        self.configured = false;
        self.output = None;
    }

    /// Takes the Popup off screen.
    fn hide(&mut self) {
        self.destroy_layer();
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
        // The Popup is never anchored to two opposite edges, so the
        // compositor leaves its size to the content.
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

/// Where the Popup sits on its output, as `[general] anchor` and
/// `margin` ask.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Placement {
    /// The place on the output the Popup sits.
    anchor: Anchor,
    /// The configured gaps, before the edges the Popup is not anchored to
    /// drop theirs.
    margin: Margin,
}

impl Placement {
    fn new(anchor: Anchor, margin: Margin) -> Self {
        Self { anchor, margin }
    }

    /// The output's edges the layer surface is anchored to.
    fn edges(&self) -> Edges {
        match self.anchor {
            Anchor::TopLeft => Edges::TOP | Edges::LEFT,
            Anchor::Top => Edges::TOP,
            Anchor::TopRight => Edges::TOP | Edges::RIGHT,
            Anchor::Left => Edges::LEFT,
            Anchor::Center => Edges::empty(),
            Anchor::Right => Edges::RIGHT,
            Anchor::BottomLeft => Edges::BOTTOM | Edges::LEFT,
            Anchor::Bottom => Edges::BOTTOM,
            Anchor::BottomRight => Edges::BOTTOM | Edges::RIGHT,
        }
    }

    /// The layer surface's margins, top, right, bottom and left: the
    /// configured gap on each anchored edge and 0 on the others. A gap too
    /// large for the protocol is clamped to its largest.
    fn margins(&self) -> [i32; 4] {
        let edges = self.edges();
        let gap = |edge: Edges, pixels: u32| {
            if edges.contains(edge) {
                i32::try_from(pixels).unwrap_or(i32::MAX)
            } else {
                0
            }
        };
        let Margin {
            top,
            right,
            bottom,
            left,
        } = self.margin;
        [
            gap(Edges::TOP, top),
            gap(Edges::RIGHT, right),
            gap(Edges::BOTTOM, bottom),
            gap(Edges::LEFT, left),
        ]
    }

    /// The height the Popup may take on an output `output_height` logical
    /// pixels tall: all of it less the configured top and bottom gaps,
    /// whichever edges are anchored, so that a Popup at its tallest keeps
    /// clear of both. None when the gaps leave no room.
    fn available_height(&self, output_height: i32) -> Option<u32> {
        let room =
            i64::from(output_height) - i64::from(self.margin.top) - i64::from(self.margin.bottom);
        u32::try_from(room).ok().filter(|&room| room > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A distinct gap on each edge, so a misplaced one shows.
    const MARGIN: Margin = Margin {
        top: 1,
        right: 2,
        bottom: 3,
        left: 4,
    };

    #[test]
    fn each_anchor_sits_on_its_edges_with_only_their_margins() {
        let cases = [
            (Anchor::TopLeft, Edges::TOP | Edges::LEFT, [1, 0, 0, 4]),
            (Anchor::Top, Edges::TOP, [1, 0, 0, 0]),
            (Anchor::TopRight, Edges::TOP | Edges::RIGHT, [1, 2, 0, 0]),
            (Anchor::Left, Edges::LEFT, [0, 0, 0, 4]),
            (Anchor::Center, Edges::empty(), [0, 0, 0, 0]),
            (Anchor::Right, Edges::RIGHT, [0, 2, 0, 0]),
            (
                Anchor::BottomLeft,
                Edges::BOTTOM | Edges::LEFT,
                [0, 0, 3, 4],
            ),
            (Anchor::Bottom, Edges::BOTTOM, [0, 0, 3, 0]),
            (
                Anchor::BottomRight,
                Edges::BOTTOM | Edges::RIGHT,
                [0, 2, 3, 0],
            ),
        ];
        for (anchor, edges, margins) in cases {
            let placement = Placement::new(anchor, MARGIN);

            assert_eq!(
                (placement.edges(), placement.margins()),
                (edges, margins),
                "{anchor:?}"
            );
        }
    }

    #[test]
    fn the_popup_keeps_clear_of_the_top_and_bottom_edges_wherever_it_is_anchored() {
        for anchor in [Anchor::BottomRight, Anchor::Top, Anchor::Center] {
            let placement = Placement::new(anchor, MARGIN);

            assert_eq!(placement.available_height(1080), Some(1076), "{anchor:?}");
            assert_eq!(placement.available_height(4), None, "{anchor:?}");
        }
    }
}
