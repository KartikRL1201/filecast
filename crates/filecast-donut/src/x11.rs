use crate::app::{DonutSelection, DonutState, parse_uri_list};
use crate::renderer::{DonutRenderer, rgba_to_argb8888};
use anyhow::{Context, Result};
use std::time::{Duration, Instant};
use x11rb::COPY_DEPTH_FROM_PARENT;
use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{
    AtomEnum, ChangeWindowAttributesAux, ClientMessageData, ClientMessageEvent, ConnectionExt,
    CreateGCAux, CreateWindowAux, EventMask, ImageFormat, PropMode, VisualClass, WindowClass,
};
use x11rb::wrapper::ConnectionExt as WrapperConnectionExt;

const KEYSYM_ESCAPE: u32 = 0xff1b;
const KEYSYM_TAB: u32 = 0xff09;
const KEYSYM_ISO_LEFT_TAB: u32 = 0xfe20;
const KEYSYM_RETURN: u32 = 0xff0d;
const KEYSYM_KP_ENTER: u32 = 0xff8d;

fn keycode_to_keysym(
    keycode: u8,
    min_keycode: u8,
    keysyms_per_keycode: usize,
    keysyms: &[u32],
) -> Option<u32> {
    if keycode < min_keycode || keysyms_per_keycode == 0 {
        return None;
    }
    let idx = (keycode - min_keycode) as usize * keysyms_per_keycode;
    keysyms.get(idx).copied()
}

fn find_argb_visual(
    conn: &impl Connection,
    screen_num: usize,
) -> Option<(u8, u32)> {
    let screen = &conn.setup().roots[screen_num];
    for depth in &screen.allowed_depths {
        if depth.depth != 32 {
            continue;
        }
        for vis in &depth.visuals {
            if vis.class == VisualClass::TRUE_COLOR {
                return Some((32, vis.visual_id));
            }
        }
    }
    None
}

pub fn run(mut state: DonutState, renderer: DonutRenderer) -> Result<DonutSelection> {
    let (conn, screen_num) = x11rb::connect(None).context("failed to connect to X11 display")?;
    let screen = conn.setup().roots[screen_num].clone();
    let root = screen.root;

    let size = state.canvas_size();
    let ptr = conn.query_pointer(root)?.reply()?;
    let win_x = (ptr.root_x as i32 - size as i32 / 2).max(0) as i16;
    let win_y = (ptr.root_y as i32 - size as i32 / 2).max(0) as i16;

    let (depth, visual) =
        find_argb_visual(&conn, screen_num).unwrap_or((COPY_DEPTH_FROM_PARENT, screen.root_visual));

    let colormap = if depth == 32 {
        let cmap = conn.generate_id()?;
        conn.create_colormap(
            x11rb::protocol::xproto::ColormapAlloc::NONE,
            cmap,
            root,
            visual,
        )?;
        Some(cmap)
    } else {
        None
    };

    let win = conn.generate_id()?;
    let mut aux = CreateWindowAux::new()
        .background_pixel(0)
        .border_pixel(0)
        .override_redirect(1)
        .event_mask(
            EventMask::EXPOSURE
                | EventMask::POINTER_MOTION
                | EventMask::BUTTON_PRESS
                | EventMask::BUTTON_RELEASE
                | EventMask::KEY_PRESS
                | EventMask::FOCUS_CHANGE,
        );
    if let Some(cmap) = colormap {
        aux = aux.colormap(cmap);
    }

    conn.create_window(
        depth,
        win,
        root,
        win_x,
        win_y,
        size as u16,
        size as u16,
        0,
        WindowClass::INPUT_OUTPUT,
        visual,
        &aux,
    )?;

    // Advertise window metadata and XDND v5 support.
    let atom_wm_class = conn.intern_atom(false, b"WM_CLASS")?.reply()?.atom;
    let atom_wm_name = conn.intern_atom(false, b"WM_NAME")?.reply()?.atom;
    let atom_xdnd_aware = conn.intern_atom(false, b"XdndAware")?.reply()?.atom;
    let atom_xdnd_enter = conn.intern_atom(false, b"XdndEnter")?.reply()?.atom;
    let atom_xdnd_position = conn.intern_atom(false, b"XdndPosition")?.reply()?.atom;
    let atom_xdnd_status = conn.intern_atom(false, b"XdndStatus")?.reply()?.atom;
    let atom_xdnd_drop = conn.intern_atom(false, b"XdndDrop")?.reply()?.atom;
    let atom_xdnd_finished = conn.intern_atom(false, b"XdndFinished")?.reply()?.atom;
    let atom_xdnd_selection = conn.intern_atom(false, b"XdndSelection")?.reply()?.atom;
    let atom_xdnd_copy = conn.intern_atom(false, b"XdndActionCopy")?.reply()?.atom;
    let atom_uri_list = conn.intern_atom(false, b"text/uri-list")?.reply()?.atom;
    let atom_prop = conn.intern_atom(false, b"FILECAST_DROP")?.reply()?.atom;

    conn.change_property8(
        PropMode::REPLACE,
        win,
        atom_wm_class,
        AtomEnum::STRING,
        b"filecast-donut\0FileCast\0",
    )?;
    conn.change_property8(
        PropMode::REPLACE,
        win,
        atom_wm_name,
        AtomEnum::STRING,
        b"FileCast Donut",
    )?;
    conn.change_property32(PropMode::REPLACE, win, atom_xdnd_aware, AtomEnum::ATOM, &[5])?;

    let gc = conn.generate_id()?;
    conn.create_gc(gc, win, &CreateGCAux::new())?;

    conn.map_window(win)?;
    conn.change_window_attributes(win, &ChangeWindowAttributesAux::new().event_mask(
        EventMask::EXPOSURE
            | EventMask::POINTER_MOTION
            | EventMask::BUTTON_PRESS
            | EventMask::BUTTON_RELEASE
            | EventMask::KEY_PRESS
            | EventMask::FOCUS_CHANGE,
    ))?;
    let _ = conn.set_input_focus(x11rb::protocol::xproto::InputFocus::PARENT, win, x11rb::CURRENT_TIME);
    conn.flush()?;

    let setup = conn.setup();
    let min_kc = setup.min_keycode;
    let kc_count = setup.max_keycode.saturating_sub(min_kc).saturating_add(1);
    let kmap = conn.get_keyboard_mapping(min_kc, kc_count)?.reply()?;
    let kpp = kmap.keysyms_per_keycode as usize;
    let keysyms = kmap.keysyms;

    let mut argb_buf = vec![0u8; (size * size * 4) as usize];
    let mut last_frame = Instant::now();
    let mut dnd_source: Option<u32> = None;

    let blit = |state: &mut DonutState, buf: &mut [u8]| -> Result<()> {
        let scale_x = state.tick();
        let pixmap = renderer.render(state, scale_x);
        rgba_to_argb8888(pixmap.data(), buf);
        conn.put_image(
            ImageFormat::Z_PIXMAP,
            win,
            gc,
            size as u16,
            size as u16,
            0,
            0,
            0,
            if depth == 32 { 32 } else { screen.root_depth },
            buf,
        )?;
        conn.flush()?;
        state.dirty = false;
        Ok(())
    };

    blit(&mut state, &mut argb_buf)?;

    loop {
        if state.selection.is_some() {
            break;
        }
        if state.dirty || (state.is_animating() && last_frame.elapsed() >= Duration::from_millis(16))
        {
            blit(&mut state, &mut argb_buf)?;
            last_frame = Instant::now();
        }

        let event = if state.is_animating() {
            match conn.poll_for_event()? {
                Some(ev) => ev,
                None => {
                    std::thread::sleep(Duration::from_millis(8));
                    continue;
                }
            }
        } else {
            conn.wait_for_event()?
        };

        match event {
            Event::Expose(_) => state.dirty = true,
            Event::MotionNotify(ev) => {
                state.update_pointer(ev.event_x as f32, ev.event_y as f32);
            }
            Event::ButtonPress(ev) => match ev.detail {
                1 => {
                    state.update_pointer(ev.event_x as f32, ev.event_y as f32);
                    state.commit_at_pointer();
                }
                3 => state.cancel(),
                4 | 5 => state.flip_from_wheel(),
                _ => {}
            },
            Event::KeyPress(ev) => match keycode_to_keysym(ev.detail, min_kc, kpp, &keysyms) {
                Some(KEYSYM_ESCAPE) => state.cancel(),
                Some(KEYSYM_TAB | KEYSYM_ISO_LEFT_TAB) => state.flip_face(),
                Some(KEYSYM_RETURN | KEYSYM_KP_ENTER) => state.commit_at_pointer(),
                _ => {}
            },
            Event::FocusOut(_) if !state.drag_mode => state.cancel(),
            Event::ClientMessage(msg) => {
                if msg.type_ == atom_xdnd_enter {
                    dnd_source = Some(msg.data.as_data32()[0]);
                } else if msg.type_ == atom_xdnd_position {
                    let src = msg.data.as_data32()[0];
                    dnd_source = Some(src);
                    let pos = msg.data.as_data32()[2];
                    let rx = (pos >> 16) as i16 - win_x;
                    let ry = (pos & 0xFFFF) as i16 - win_y;
                    state.update_pointer(rx as f32, ry as f32);

                    let status = ClientMessageEvent {
                        response_type: x11rb::protocol::xproto::CLIENT_MESSAGE_EVENT,
                        format: 32,
                        sequence: 0,
                        window: src,
                        type_: atom_xdnd_status,
                        data: ClientMessageData::from([win, 1, 0, 0, atom_xdnd_copy]),
                    };
                    conn.send_event(false, src, EventMask::NO_EVENT, status)?;
                    conn.flush()?;
                } else if msg.type_ == atom_xdnd_drop {
                    let src = msg.data.as_data32()[0];
                    dnd_source = Some(src);
                    conn.convert_selection(
                        win,
                        atom_xdnd_selection,
                        atom_uri_list,
                        atom_prop,
                        x11rb::CURRENT_TIME,
                    )?;
                    conn.flush()?;
                }
            }
            Event::SelectionNotify(sel) if sel.property == atom_prop => {
                let reply = conn
                    .get_property(true, win, atom_prop, AtomEnum::ANY, 0, 65536)?
                    .reply()?;
                let raw = String::from_utf8_lossy(&reply.value);
                let files = parse_uri_list(&raw);
                if !files.is_empty() {
                    state.set_files(files);
                }
                state.commit_at_pointer();
                if let Some(src) = dnd_source.take() {
                    let fin = ClientMessageEvent {
                        response_type: x11rb::protocol::xproto::CLIENT_MESSAGE_EVENT,
                        format: 32,
                        sequence: 0,
                        window: src,
                        type_: atom_xdnd_finished,
                        data: ClientMessageData::from([win, 1, atom_xdnd_copy, 0, 0]),
                    };
                    conn.send_event(false, src, EventMask::NO_EVENT, fin)?;
                    conn.flush()?;
                }
            }
            _ => {}
        }
    }

    Ok(state.selection.unwrap_or_else(DonutSelection::cancelled))
}
