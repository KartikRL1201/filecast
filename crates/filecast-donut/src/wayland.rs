use crate::app::{DonutSelection, DonutState, parse_uri_list};
use crate::renderer::{DonutRenderer, rgba_to_argb8888};
use anyhow::{Context, Result, anyhow};
use rustix::fs::{MemfdFlags, SeekFrom, ftruncate, memfd_create, seek};
use rustix::pipe::pipe;
use std::io::Read;
use std::os::fd::{AsFd, OwnedFd};
use std::time::{Duration, Instant};
use wayland_client::protocol::{
    wl_buffer, wl_compositor, wl_data_device, wl_data_device_manager, wl_data_offer, wl_keyboard,
    wl_pointer, wl_registry, wl_seat, wl_shm, wl_shm_pool, wl_surface,
};
use wayland_client::{Connection, Dispatch, QueueHandle, WEnum, event_created_child};
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};
use xkbcommon::xkb;

const BTN_LEFT: u32 = 272;
const BTN_RIGHT: u32 = 273;
const KEYSYM_ESCAPE: u32 = 0xff1b;
const KEYSYM_TAB: u32 = 0xff09;
const KEYSYM_ISO_LEFT_TAB: u32 = 0xfe20;
const KEYSYM_RETURN: u32 = 0xff0d;
const KEYSYM_KP_ENTER: u32 = 0xff8d;

struct PendingOffer {
    offer: wl_data_offer::WlDataOffer,
    has_uri_list: bool,
}

struct WaylandApp {
    state: DonutState,
    renderer: DonutRenderer,
    compositor: Option<wl_compositor::WlCompositor>,
    shm: Option<wl_shm::WlShm>,
    wm_base: Option<xdg_wm_base::XdgWmBase>,
    seat: Option<wl_seat::WlSeat>,
    data_mgr: Option<wl_data_device_manager::WlDataDeviceManager>,
    surface: Option<wl_surface::WlSurface>,
    xdg_surface: Option<xdg_surface::XdgSurface>,
    toplevel: Option<xdg_toplevel::XdgToplevel>,
    pointer: Option<wl_pointer::WlPointer>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    xkb_context: xkb::Context,
    xkb_state: Option<xkb::State>,
    data_device: Option<wl_data_device::WlDataDevice>,
    shm_fd: OwnedFd,
    shm_pool: Option<wl_shm_pool::WlShmPool>,
    buffer: Option<wl_buffer::WlBuffer>,
    argb_buf: Vec<u8>,
    canvas_size: u32,
    configured: bool,
    was_activated: bool,
    saw_key_focus: bool,
    current_offer: Option<PendingOffer>,
    drag_offer: Option<PendingOffer>,
    drag_serial: u32,
    last_frame: Instant,
    done: bool,
}

impl WaylandApp {
    fn redraw(&mut self) -> Result<()> {
        let Some(surface) = self.surface.as_ref() else {
            return Ok(());
        };
        let Some(buffer) = self.buffer.as_ref() else {
            return Ok(());
        };

        let scale_x = self.state.tick();
        let pixmap = self.renderer.render(&self.state, scale_x);
        rgba_to_argb8888(pixmap.data(), &mut self.argb_buf);

        seek(&self.shm_fd, SeekFrom::Start(0)).context("shm seek failed")?;
        let mut written = 0usize;
        while written < self.argb_buf.len() {
            let n = rustix::io::write(&self.shm_fd, &self.argb_buf[written..])
                .context("shm write failed")?;
            written += n;
        }

        surface.attach(Some(buffer), 0, 0);
        surface.damage_buffer(0, 0, self.canvas_size as i32, self.canvas_size as i32);
        surface.commit();
        self.state.dirty = false;
        self.last_frame = Instant::now();
        Ok(())
    }

    fn read_uri_list(&self, offer: &wl_data_offer::WlDataOffer) -> Vec<std::path::PathBuf> {
        let Ok((read_fd, write_fd)) = pipe() else {
            return Vec::new();
        };
        offer.receive("text/uri-list".into(), write_fd.as_fd());
        drop(write_fd);
        let mut raw = String::new();
        let mut file = std::fs::File::from(read_fd);
        let _ = file.read_to_string(&mut raw);
        parse_uri_list(&raw)
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for WaylandApp {
    fn event(
        app: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            match interface.as_str() {
                "wl_compositor" => {
                    app.compositor =
                        Some(registry.bind::<wl_compositor::WlCompositor, _, _>(name, version.min(6), qh, ()));
                }
                "wl_shm" => {
                    app.shm = Some(registry.bind::<wl_shm::WlShm, _, _>(name, version.min(1), qh, ()));
                }
                "xdg_wm_base" => {
                    app.wm_base =
                        Some(registry.bind::<xdg_wm_base::XdgWmBase, _, _>(name, version.min(5), qh, ()));
                }
                "wl_seat" => {
                    app.seat = Some(registry.bind::<wl_seat::WlSeat, _, _>(name, version.min(7), qh, ()));
                }
                "wl_data_device_manager" => {
                    app.data_mgr = Some(registry.bind::<wl_data_device_manager::WlDataDeviceManager, _, _>(
                        name,
                        version.min(3),
                        qh,
                        (),
                    ));
                }
                _ => {}
            }
        }
    }
}

impl Dispatch<wl_compositor::WlCompositor, ()> for WaylandApp {
    fn event(_: &mut Self, _: &wl_compositor::WlCompositor, _: wl_compositor::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<wl_surface::WlSurface, ()> for WaylandApp {
    fn event(_: &mut Self, _: &wl_surface::WlSurface, _: wl_surface::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<wl_shm::WlShm, ()> for WaylandApp {
    fn event(_: &mut Self, _: &wl_shm::WlShm, _: wl_shm::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<wl_shm_pool::WlShmPool, ()> for WaylandApp {
    fn event(_: &mut Self, _: &wl_shm_pool::WlShmPool, _: wl_shm_pool::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<wl_buffer::WlBuffer, ()> for WaylandApp {
    fn event(_: &mut Self, _: &wl_buffer::WlBuffer, _: wl_buffer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<xdg_wm_base::XdgWmBase, ()> for WaylandApp {
    fn event(
        _: &mut Self,
        wm_base: &xdg_wm_base::XdgWmBase,
        event: xdg_wm_base::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            wm_base.pong(serial);
        }
    }
}

impl Dispatch<xdg_surface::XdgSurface, ()> for WaylandApp {
    fn event(
        app: &mut Self,
        xdg_surface: &xdg_surface::XdgSurface,
        event: xdg_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            xdg_surface.ack_configure(serial);
            app.configured = true;
            app.state.dirty = true;
        }
    }
}

impl Dispatch<xdg_toplevel::XdgToplevel, ()> for WaylandApp {
    fn event(
        app: &mut Self,
        _: &xdg_toplevel::XdgToplevel,
        event: xdg_toplevel::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            xdg_toplevel::Event::Close => {
                app.state.cancel();
                app.done = true;
            }
            xdg_toplevel::Event::Configure { states, .. } => {
                // On Wayland, `states` is an array of native-endian u32 `xdg_toplevel::State` values.
                // State::Activated == 4. Losing activation means the user clicked outside / switched windows.
                let activated_u32 = xdg_toplevel::State::Activated as u32;
                let is_activated = states
                    .chunks_exact(4)
                    .any(|b| u32::from_ne_bytes([b[0], b[1], b[2], b[3]]) == activated_u32);

                if is_activated {
                    app.was_activated = true;
                } else if app.was_activated && !app.state.drag_mode {
                    app.state.cancel();
                    app.done = true;
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for WaylandApp {
    fn event(
        app: &mut Self,
        seat: &wl_seat::WlSeat,
        event: wl_seat::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(caps),
        } = event
        {
            if caps.contains(wl_seat::Capability::Pointer) && app.pointer.is_none() {
                app.pointer = Some(seat.get_pointer(qh, ()));
            }
            if caps.contains(wl_seat::Capability::Keyboard) && app.keyboard.is_none() {
                app.keyboard = Some(seat.get_keyboard(qh, ()));
            }
        }
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for WaylandApp {
    fn event(
        app: &mut Self,
        _: &wl_pointer::WlPointer,
        event: wl_pointer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_pointer::Event::Motion {
                surface_x,
                surface_y,
                ..
            } => {
                app.state.update_pointer(surface_x as f32, surface_y as f32);
            }
            wl_pointer::Event::Button {
                button,
                state: WEnum::Value(wl_pointer::ButtonState::Pressed),
                ..
            } => {
                if button == BTN_RIGHT {
                    app.state.cancel();
                    app.done = true;
                } else if button == BTN_LEFT {
                    app.state.commit_at_pointer();
                    if app.state.selection.is_some() {
                        app.done = true;
                    }
                }
            }
            wl_pointer::Event::Axis {
                axis: WEnum::Value(wl_pointer::Axis::VerticalScroll),
                value,
                ..
            } => {
                if value.abs() > 0.1 {
                    app.state.flip_from_wheel();
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for WaylandApp {
    fn event(
        app: &mut Self,
        _: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_keyboard::Event::Keymap {
                format: WEnum::Value(wl_keyboard::KeymapFormat::XkbV1),
                fd,
                size,
            } => {
                // SAFETY: compositor provides a valid XKB v1 keymap fd of length `size`.
                let mut file = std::fs::File::from(fd);
                let mut bytes = vec![0u8; size as usize];
                if file.read_exact(&mut bytes).is_ok() {
                    if let Some(end) = bytes.iter().position(|&b| b == 0) {
                        bytes.truncate(end);
                    }
                    if let Ok(keymap_str) = std::str::from_utf8(&bytes)
                        && let Some(keymap) = xkb::Keymap::new_from_string(
                            &app.xkb_context,
                            keymap_str.to_string(),
                            xkb::KEYMAP_FORMAT_TEXT_V1,
                            xkb::KEYMAP_COMPILE_NO_FLAGS,
                        )
                    {
                        app.xkb_state = Some(xkb::State::new(&keymap));
                    }
                }
            }
            wl_keyboard::Event::Modifiers {
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
                ..
            } => {
                if let Some(st) = app.xkb_state.as_mut() {
                    st.update_mask(mods_depressed, mods_latched, mods_locked, 0, 0, group);
                }
            }
            wl_keyboard::Event::Enter { .. } => {
                app.saw_key_focus = true;
            }
            wl_keyboard::Event::Leave { .. } => {
                if app.saw_key_focus && !app.state.drag_mode {
                    app.state.cancel();
                    app.done = true;
                }
            }
            wl_keyboard::Event::Key {
                key,
                state: WEnum::Value(wl_keyboard::KeyState::Pressed),
                ..
            } => {
                // Translate physical evdev keycode (+8 for XKB) through the active compositor keymap
                // so remaps like `caps:escape` / `caps:swapescape` work seamlessly.
                let sym = app
                    .xkb_state
                    .as_ref()
                    .map(|st| st.key_get_one_sym(xkb::Keycode::new(key + 8)).raw());

                match sym {
                    Some(KEYSYM_ESCAPE) | None if sym == Some(KEYSYM_ESCAPE) || (sym.is_none() && key == 1) => {
                        app.state.cancel();
                        app.done = true;
                    }
                    Some(KEYSYM_TAB | KEYSYM_ISO_LEFT_TAB) | None
                        if matches!(sym, Some(KEYSYM_TAB | KEYSYM_ISO_LEFT_TAB))
                            || (sym.is_none() && key == 15) =>
                    {
                        app.state.flip_face();
                    }
                    Some(KEYSYM_RETURN | KEYSYM_KP_ENTER) | None
                        if matches!(sym, Some(KEYSYM_RETURN | KEYSYM_KP_ENTER))
                            || (sym.is_none() && key == 28) =>
                    {
                        app.state.commit_at_pointer();
                        if app.state.selection.is_some() {
                            app.done = true;
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_data_device_manager::WlDataDeviceManager, ()> for WaylandApp {
    fn event(
        _: &mut Self,
        _: &wl_data_device_manager::WlDataDeviceManager,
        _: wl_data_device_manager::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_data_offer::WlDataOffer, ()> for WaylandApp {
    fn event(
        app: &mut Self,
        offer: &wl_data_offer::WlDataOffer,
        event: wl_data_offer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_data_offer::Event::Offer { mime_type } = event
            && mime_type == "text/uri-list"
            && let Some(pending) = app.current_offer.as_mut()
            && pending.offer == *offer
        {
            pending.has_uri_list = true;
        }
    }
}

impl Dispatch<wl_data_device::WlDataDevice, ()> for WaylandApp {
    fn event(
        app: &mut Self,
        _: &wl_data_device::WlDataDevice,
        event: wl_data_device::Event,
        _: &(),
        conn: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_data_device::Event::DataOffer { id } => {
                app.current_offer = Some(PendingOffer {
                    offer: id,
                    has_uri_list: false,
                });
            }
            wl_data_device::Event::Enter {
                serial,
                x,
                y,
                id,
                ..
            } => {
                app.drag_serial = serial;
                if let Some(offer_obj) = id {
                    let has_uri = app
                        .current_offer
                        .as_ref()
                        .is_some_and(|p| p.offer == offer_obj && p.has_uri_list);
                    if has_uri {
                        offer_obj.accept(serial, Some("text/uri-list".into()));
                        offer_obj.set_actions(
                            wl_data_device_manager::DndAction::Copy,
                            wl_data_device_manager::DndAction::Copy,
                        );
                        let _ = conn.flush();
                        let files = app.read_uri_list(&offer_obj);
                        if !files.is_empty() {
                            app.state.set_files(files);
                        }
                        app.drag_offer = Some(PendingOffer {
                            offer: offer_obj,
                            has_uri_list: true,
                        });
                    } else {
                        offer_obj.accept(serial, None);
                    }
                }
                app.state.update_pointer(x as f32, y as f32);
            }
            wl_data_device::Event::Motion { x, y, .. } => {
                app.state.update_pointer(x as f32, y as f32);
            }
            wl_data_device::Event::Leave => {
                if let Some(old) = app.drag_offer.take() {
                    old.offer.destroy();
                }
            }
            wl_data_device::Event::Drop => {
                if let Some(active) = app.drag_offer.take() {
                    if app.state.files.is_empty() {
                        let files = app.read_uri_list(&active.offer);
                        if !files.is_empty() {
                            app.state.set_files(files);
                        }
                    }
                    app.state.commit_at_pointer();
                    active.offer.finish();
                    active.offer.destroy();
                    if app.state.selection.is_some() {
                        app.done = true;
                    }
                }
            }
            _ => {}
        }
    }

    event_created_child!(WaylandApp, wl_data_device::WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (wl_data_offer::WlDataOffer, ()),
    ]);
}

pub fn run(state: DonutState, renderer: DonutRenderer) -> Result<DonutSelection> {
    let conn = Connection::connect_to_env().context("failed to connect to Wayland display")?;
    let display = conn.display();
    let mut queue = conn.new_event_queue();
    let qh = queue.handle();

    let size = state.canvas_size();
    let byte_len = (size * size * 4) as usize;
    let shm_fd = memfd_create("filecast-donut-shm", MemfdFlags::CLOEXEC)
        .context("memfd_create failed")?;
    ftruncate(&shm_fd, byte_len as u64).context("ftruncate shm failed")?;

    let mut app = WaylandApp {
        state,
        renderer,
        compositor: None,
        shm: None,
        wm_base: None,
        seat: None,
        data_mgr: None,
        surface: None,
        xdg_surface: None,
        toplevel: None,
        pointer: None,
        keyboard: None,
        xkb_context: xkb::Context::new(xkb::CONTEXT_NO_FLAGS),
        xkb_state: None,
        data_device: None,
        shm_fd,
        shm_pool: None,
        buffer: None,
        argb_buf: vec![0u8; byte_len],
        canvas_size: size,
        configured: false,
        was_activated: false,
        saw_key_focus: false,
        current_offer: None,
        drag_offer: None,
        drag_serial: 0,
        last_frame: Instant::now(),
        done: false,
    };

    display.get_registry(&qh, ());
    queue.roundtrip(&mut app).context("wayland roundtrip 1 failed")?;

    let compositor = app
        .compositor
        .clone()
        .ok_or_else(|| anyhow!("compositor missing wl_compositor"))?;
    let shm = app
        .shm
        .clone()
        .ok_or_else(|| anyhow!("compositor missing wl_shm"))?;
    let wm_base = app
        .wm_base
        .clone()
        .ok_or_else(|| anyhow!("compositor missing xdg_wm_base"))?;

    let surface = compositor.create_surface(&qh, ());
    let xdg_surface = wm_base.get_xdg_surface(&surface, &qh, ());
    let toplevel = xdg_surface.get_toplevel(&qh, ());
    toplevel.set_app_id("filecast-donut".into());
    toplevel.set_title("FileCast Donut".into());
    toplevel.set_min_size(size as i32, size as i32);
    toplevel.set_max_size(size as i32, size as i32);

    let pool = shm.create_pool(app.shm_fd.as_fd(), byte_len as i32, &qh, ());
    let buffer = pool.create_buffer(
        0,
        size as i32,
        size as i32,
        (size * 4) as i32,
        wl_shm::Format::Argb8888,
        &qh,
        (),
    );

    if let (Some(mgr), Some(seat)) = (app.data_mgr.as_ref(), app.seat.as_ref()) {
        app.data_device = Some(mgr.get_data_device(seat, &qh, ()));
    }

    surface.commit();

    app.surface = Some(surface);
    app.xdg_surface = Some(xdg_surface);
    app.toplevel = Some(toplevel);
    app.shm_pool = Some(pool);
    app.buffer = Some(buffer);

    queue.roundtrip(&mut app).context("wayland roundtrip 2 failed")?;

    while !app.done {
        if app.configured && (app.state.dirty || app.state.is_animating()) {
            let min_gap = Duration::from_millis(16);
            if !app.state.is_animating() || app.last_frame.elapsed() >= min_gap {
                app.redraw()?;
                let _ = conn.flush();
            }
        }

        if app.state.is_animating() {
            queue.dispatch_pending(&mut app)?;
            let _ = conn.flush();
            std::thread::sleep(Duration::from_millis(8));
        } else {
            queue.blocking_dispatch(&mut app)?;
        }
    }

    Ok(app
        .state
        .selection
        .unwrap_or_else(DonutSelection::cancelled))
}
