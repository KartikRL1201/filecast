use filecast_core::config::TriggerConfig;
use std::fs::{self, File};
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

// Linux input event constants (<linux/input-event-codes.h>).
const EV_KEY: u16 = 0x01;
const EV_REL: u16 = 0x02;
const EV_ABS: u16 = 0x03;

const REL_X: u16 = 0x00;
const REL_Y: u16 = 0x01;
const ABS_X: u16 = 0x00;
const ABS_Y: u16 = 0x01;

const KEY_LEFTCTRL: u16 = 29;
const KEY_RIGHTCTRL: u16 = 97;
const KEY_LEFTSHIFT: u16 = 42;
const KEY_RIGHTSHIFT: u16 = 54;
const KEY_LEFTALT: u16 = 56;
const KEY_RIGHTALT: u16 = 100;
const KEY_CAPSLOCK: u16 = 58;
const KEY_LEFTMETA: u16 = 125;
const KEY_RIGHTMETA: u16 = 126;
const BTN_LEFT: u16 = 0x110;

/// Logical modifier remaps loaded from `XKB_DEFAULT_OPTIONS` or KDE's `~/.config/kxkbrc`
/// so global drag triggers also follow swapped modifiers (e.g., `ctrl:swapcaps`, `altwin:swap_alt_win`).
#[derive(Debug, Clone, Copy, Default)]
pub struct ModifierRemap {
    pub caps_is_ctrl: bool,
    pub swap_caps_ctrl: bool,
    pub rctrl_is_ralt: bool,
    pub swap_alt_win: bool,
    pub swap_lalt_lwin: bool,
}

impl ModifierRemap {
    pub fn from_xkb_options(opts: &str) -> Self {
        let mut r = Self::default();
        for tok in opts.split(',').map(str::trim) {
            match tok {
                "ctrl:nocaps" | "caps:ctrl_modifier" => r.caps_is_ctrl = true,
                "ctrl:swapcaps" => r.swap_caps_ctrl = true,
                "ctrl:rctrl_ralt" => r.rctrl_is_ralt = true,
                "altwin:swap_alt_win" => r.swap_alt_win = true,
                "altwin:swap_lalt_lwin" => r.swap_lalt_lwin = true,
                _ => {}
            }
        }
        r
    }

    pub fn detect() -> Self {
        if let Ok(env_opts) = std::env::var("XKB_DEFAULT_OPTIONS")
            && !env_opts.trim().is_empty()
        {
            return Self::from_xkb_options(&env_opts);
        }
        let cfg_home = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")));
        if let Some(path) = cfg_home.map(|d| d.join("kxkbrc"))
            && let Ok(text) = fs::read_to_string(path)
        {
            for line in text.lines() {
                if let Some(val) = line.trim().strip_prefix("Options=") {
                    return Self::from_xkb_options(val);
                }
            }
        }
        Self::default()
    }

    fn resolve_key(self, code: u16) -> u16 {
        match code {
            KEY_CAPSLOCK if self.swap_caps_ctrl || self.caps_is_ctrl => KEY_LEFTCTRL,
            KEY_LEFTCTRL if self.swap_caps_ctrl => KEY_CAPSLOCK,
            KEY_RIGHTCTRL if self.rctrl_is_ralt => KEY_RIGHTALT,
            KEY_LEFTALT if self.swap_alt_win || self.swap_lalt_lwin => KEY_LEFTMETA,
            KEY_LEFTMETA if self.swap_alt_win || self.swap_lalt_lwin => KEY_LEFTALT,
            KEY_RIGHTALT if self.swap_alt_win => KEY_RIGHTMETA,
            KEY_RIGHTMETA if self.swap_alt_win => KEY_RIGHTALT,
            other => other,
        }
    }
}

/// Exact layout of Linux `struct input_event` on 64-bit platforms (`24` bytes).
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct InputEvent {
    tv_sec: i64,
    tv_usec: i64,
    type_: u16,
    code: u16,
    value: i32,
}

const EVENT_SIZE: usize = std::mem::size_of::<InputEvent>();

#[derive(Debug, Default)]
pub struct GestureState {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub btn_left: bool,
    pub modifier_at_press: bool,
    pub dx: f32,
    pub dy: f32,
    pub last_abs_x: Option<i32>,
    pub last_abs_y: Option<i32>,
    pub fired_this_drag: bool,
    pub remap: ModifierRemap,
}

impl GestureState {
    fn modifiers_match(&self, cfg: &TriggerConfig) -> bool {
        if cfg.modifiers.is_empty() {
            return false;
        }
        let need_ctrl = cfg.modifiers.iter().any(|m| m.eq_ignore_ascii_case("ctrl"));
        let need_shift = cfg.modifiers.iter().any(|m| m.eq_ignore_ascii_case("shift"));
        let need_alt = cfg.modifiers.iter().any(|m| m.eq_ignore_ascii_case("alt"));
        (!need_ctrl || self.ctrl) && (!need_shift || self.shift) && (!need_alt || self.alt)
    }

    pub fn feed_event(&mut self, ev_type: u16, code: u16, value: i32, cfg: &TriggerConfig) -> bool {
        match ev_type {
            EV_KEY => match self.remap.resolve_key(code) {
                KEY_LEFTCTRL | KEY_RIGHTCTRL => self.ctrl = value != 0,
                KEY_LEFTSHIFT | KEY_RIGHTSHIFT => self.shift = value != 0,
                KEY_LEFTALT | KEY_RIGHTALT => self.alt = value != 0,
                BTN_LEFT => {
                    if value == 1 {
                        self.btn_left = true;
                        self.modifier_at_press = self.modifiers_match(cfg);
                        self.dx = 0.0;
                        self.dy = 0.0;
                        self.last_abs_x = None;
                        self.last_abs_y = None;
                        self.fired_this_drag = false;
                    } else if value == 0 {
                        self.btn_left = false;
                        self.modifier_at_press = false;
                        self.dx = 0.0;
                        self.dy = 0.0;
                        self.last_abs_x = None;
                        self.last_abs_y = None;
                        self.fired_this_drag = false;
                    }
                }
                _ => {}
            },
            EV_REL if self.btn_left => {
                if code == REL_X {
                    self.dx += value as f32;
                } else if code == REL_Y {
                    self.dy += value as f32;
                }
            }
            EV_ABS if self.btn_left => {
                if code == ABS_X {
                    if let Some(prev) = self.last_abs_x {
                        self.dx += (value - prev) as f32 * 0.25;
                    }
                    self.last_abs_x = Some(value);
                } else if code == ABS_Y {
                    if let Some(prev) = self.last_abs_y {
                        self.dy += (value - prev) as f32 * 0.25;
                    }
                    self.last_abs_y = Some(value);
                }
            }
            _ => {}
        }

        if self.btn_left && !self.fired_this_drag {
            let mod_ok = if cfg.allow_late_modifier {
                self.modifiers_match(cfg)
            } else {
                self.modifier_at_press
            };
            let dist = (self.dx * self.dx + self.dy * self.dy).sqrt();
            if mod_ok && dist >= cfg.drag_threshold_px as f32 {
                self.fired_this_drag = true;
                return true;
            }
        }
        false
    }
}

fn open_input_devices() -> Vec<(PathBuf, File)> {
    let Ok(entries) = fs::read_dir("/dev/input") else {
        return Vec::new();
    };
    let mut devices = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if !name_str.starts_with("event") {
            continue;
        }
        let path = entry.path();
        if let Ok(file) = fs::OpenOptions::new()
            .read(true)
            .custom_flags(0o4000 /* O_NONBLOCK */)
            .open(&path)
        {
            devices.push((path, file));
        }
    }
    devices
}

/// Spawns a background reader thread watching `/dev/input/event*` for the configured drag gesture.
/// Returns `true` if at least one input device could be opened (user has `input` group access).
pub fn spawn_listener<F>(
    cfg: TriggerConfig,
    paused: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    on_trigger: F,
) -> bool
where
    F: Fn() + Send + 'static,
{
    let mut devices = open_input_devices();
    if devices.is_empty() {
        return false;
    }

    std::thread::Builder::new()
        .name("filecast-evdev".into())
        .spawn(move || {
            use rustix::event::{PollFd, PollFlags, Timespec, poll};

            let mut state = GestureState {
                remap: ModifierRemap::detect(),
                ..Default::default()
            };
            let mut buf = [0u8; EVENT_SIZE * 16];

            while !stop.load(Ordering::Relaxed) {
                let mut poll_fds: Vec<PollFd<'_>> = devices
                    .iter()
                    .map(|(_, f)| PollFd::new(f, PollFlags::IN))
                    .collect();

                let timeout = Timespec {
                    tv_sec: 0,
                    tv_nsec: 250_000_000,
                };
                if poll(&mut poll_fds, Some(&timeout)).is_err() {
                    std::thread::sleep(Duration::from_millis(50));
                    continue;
                }

                let ready: Vec<usize> = poll_fds
                    .iter()
                    .enumerate()
                    .filter_map(|(idx, pfd)| {
                        pfd.revents().contains(PollFlags::IN).then_some(idx)
                    })
                    .collect();
                drop(poll_fds);

                for idx in ready {
                    let file = &mut devices[idx].1;
                    loop {
                        match file.read(&mut buf) {
                            Ok(n) if n >= EVENT_SIZE => {
                                for chunk in buf[..n].chunks_exact(EVENT_SIZE) {
                                    // SAFETY: `InputEvent` is `#[repr(C)]` plain integers of exact size `EVENT_SIZE`.
                                    let ev: InputEvent = unsafe {
                                        std::ptr::read_unaligned(chunk.as_ptr() as *const InputEvent)
                                    };
                                    if state.feed_event(ev.type_, ev.code, ev.value, &cfg)
                                        && !paused.load(Ordering::Relaxed)
                                    {
                                        on_trigger();
                                    }
                                }
                            }
                            Ok(_) | Err(_) => break,
                        }
                    }
                }
            }
        })
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ctrl_drag_fires_once_per_drag() {
        let cfg = TriggerConfig {
            modifiers: vec!["Ctrl".into()],
            drag_threshold_px: 14,
            allow_late_modifier: true,
            excluded_apps: vec![],
        };
        let mut st = GestureState::default();
        assert!(!st.feed_event(EV_KEY, KEY_LEFTCTRL, 1, &cfg));
        assert!(!st.feed_event(EV_KEY, BTN_LEFT, 1, &cfg));
        assert!(!st.feed_event(EV_REL, REL_X, 6, &cfg));
        assert!(st.feed_event(EV_REL, REL_X, 12, &cfg));
        // Does not fire repeatedly during same drag.
        assert!(!st.feed_event(EV_REL, REL_X, 20, &cfg));
        // Reset on release allows next drag.
        assert!(!st.feed_event(EV_KEY, BTN_LEFT, 0, &cfg));
        assert!(!st.feed_event(EV_KEY, BTN_LEFT, 1, &cfg));
        assert!(st.feed_event(EV_REL, REL_Y, 20, &cfg));
    }

    #[test]
    fn plain_drag_without_modifier_does_not_fire() {
        let cfg = TriggerConfig::default();
        let mut st = GestureState::default();
        assert!(!st.feed_event(EV_KEY, BTN_LEFT, 1, &cfg));
        assert!(!st.feed_event(EV_REL, REL_X, 100, &cfg));
    }

    #[test]
    fn respects_xkb_ctrl_swapcaps_modifier_remap() {
        let cfg = TriggerConfig::default();
        let mut st = GestureState {
            remap: ModifierRemap::from_xkb_options("ctrl:swapcaps"),
            ..Default::default()
        };
        // Physical Left Ctrl is now Caps Lock -> does not trigger.
        assert!(!st.feed_event(EV_KEY, KEY_LEFTCTRL, 1, &cfg));
        assert!(!st.feed_event(EV_KEY, BTN_LEFT, 1, &cfg));
        assert!(!st.feed_event(EV_REL, REL_X, 30, &cfg));
        assert!(!st.feed_event(EV_KEY, BTN_LEFT, 0, &cfg));
        assert!(!st.feed_event(EV_KEY, KEY_LEFTCTRL, 0, &cfg));
        // Physical Caps Lock is now logical Ctrl -> triggers.
        assert!(!st.feed_event(EV_KEY, KEY_CAPSLOCK, 1, &cfg));
        assert!(!st.feed_event(EV_KEY, BTN_LEFT, 1, &cfg));
        assert!(st.feed_event(EV_REL, REL_X, 30, &cfg));
    }
}
