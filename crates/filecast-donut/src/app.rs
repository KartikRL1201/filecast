use filecast_core::config::Config;
use filecast_core::donut_math::{DonutLayout, HitZone, flip_scale_x, hit_test};
use filecast_core::formats::{FileFormat, detect_format};
use filecast_core::presets::{Preset, ToolbarProfile, select_profile};
use serde::Serialize;
use std::path::PathBuf;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DonutFace {
    Front,
    Back,
}

#[derive(Debug, Clone, Serialize)]
pub struct DonutSelection {
    pub cancelled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preset_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_format: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<PathBuf>,
}

impl DonutSelection {
    pub fn cancelled() -> Self {
        Self {
            cancelled: true,
            preset_id: None,
            label: None,
            target_format: None,
            files: Vec::new(),
        }
    }
}

pub struct DonutState {
    pub config: Config,
    pub layout: DonutLayout,
    pub files: Vec<PathBuf>,
    pub profile_name: String,
    pub front_slices: Vec<Preset>,
    pub back_slices: Vec<Preset>,
    pub face: DonutFace,
    pub active_group: Option<Preset>,
    pub hovered: HitZone,
    pub drag_mode: bool,
    pub selection: Option<DonutSelection>,
    pub progress: Option<f32>,
    flip_started_at: Option<Instant>,
    flip_swapped: bool,
    last_wheel_at: Option<Instant>,
    pub dirty: bool,
}

const FLIP_DURATION: Duration = Duration::from_millis(190);
const WHEEL_QUIET_MS: Duration = Duration::from_millis(220);

impl DonutState {
    pub fn new(config: Config, files: Vec<PathBuf>, drag_mode: bool) -> Self {
        let layout = DonutLayout {
            inner_radius: config.donut.inner_radius,
            outer_radius: config.donut.outer_radius,
            slice_gap_deg: config.donut.slice_gap_deg,
            start_angle_rad: -std::f32::consts::FRAC_PI_2,
        };

        let mut state = Self {
            config,
            layout,
            files: Vec::new(),
            profile_name: String::new(),
            front_slices: Vec::new(),
            back_slices: Vec::new(),
            face: DonutFace::Front,
            active_group: None,
            hovered: HitZone::Outside,
            drag_mode,
            selection: None,
            progress: None,
            flip_started_at: None,
            flip_swapped: false,
            last_wheel_at: None,
            dirty: true,
        };

        state.set_files(files);
        state
    }

    /// Loads dragged/selected files and resolves the matching profile + front/back slices.
    pub fn set_files(&mut self, files: Vec<PathBuf>) {
        self.files = files;
        self.active_group = None;
        self.face = DonutFace::Front;
        self.hovered = HitZone::Outside;

        let detected: Vec<&FileFormat> = self
            .files
            .iter()
            .filter_map(|p| detect_format(p))
            .collect();

        let profile: Option<&ToolbarProfile> = select_profile(&self.config.profiles, &detected);
        let single_fmt = if detected.len() == 1 && self.files.len() == 1 {
            Some(detected[0].id)
        } else {
            None
        };
        let multi_files = self.files.len() > 1;
        let all_same_fmt = (!detected.is_empty()
            && detected.len() == self.files.len()
            && detected.iter().all(|f| f.id == detected[0].id))
            .then_some(detected[0].id);

        let keep_preset = |p: &Preset| -> bool {
            // Never offer "Merge" for a single file — it only makes sense for 2+ files.
            if p.combine && p.target_format == "pdf" && !multi_files {
                return false;
            }
            // Hide a target format identical to the input file(s)' own format (unless packing a folder).
            if let Some(same_id) = all_same_fmt.or(single_fmt)
                && !p.combine
                && p.target_format.eq_ignore_ascii_case(same_id)
            {
                return false;
            }
            true
        };

        match profile {
            Some(p) => {
                self.profile_name = if self.files.is_empty() && self.drag_mode {
                    "Drop files".into()
                } else if let Some(fmt) = detected.first().filter(|_| self.files.len() == 1) {
                    fmt.id.to_ascii_uppercase()
                } else {
                    p.name.clone()
                };
                self.front_slices = p
                    .front_presets
                    .iter()
                    .filter_map(|id| self.config.preset_by_id(id).cloned())
                    .filter(keep_preset)
                    .collect();
                self.back_slices = p
                    .back_presets
                    .iter()
                    .filter_map(|id| self.config.preset_by_id(id).cloned())
                    .filter(keep_preset)
                    .collect();
            }
            None => {
                self.profile_name = "FileCast".into();
                self.front_slices = Vec::new();
                self.back_slices = Vec::new();
            }
        }
        self.dirty = true;
    }

    pub fn active_slices(&self) -> Vec<Preset> {
        if let Some(group) = &self.active_group {
            return group
                .group_members
                .iter()
                .filter_map(|id| self.config.preset_by_id(id).cloned())
                .collect();
        }
        match self.face {
            DonutFace::Front => self.front_slices.clone(),
            DonutFace::Back => self.back_slices.clone(),
        }
    }

    pub fn has_back_face(&self) -> bool {
        self.active_group.is_none() && !self.back_slices.is_empty()
    }

    pub fn canvas_size(&self) -> u32 {
        let padding = 28.0;
        let dim = (self.layout.outer_radius + padding) * 2.0;
        dim.ceil() as u32
    }

    pub fn update_pointer(&mut self, x: f32, y: f32) {
        let half = self.canvas_size() as f32 * 0.5;
        let count = self.active_slices().len();
        let next = hit_test(x - half, y - half, count, &self.layout);
        if next != self.hovered {
            self.hovered = next;
            self.dirty = true;
        }
    }

    pub fn flip_face(&mut self) {
        if self.active_group.is_some() {
            self.active_group = None;
            self.hovered = HitZone::Outside;
            self.dirty = true;
            return;
        }
        if self.back_slices.is_empty() {
            return;
        }
        if self.config.general.reduce_motion {
            self.face = match self.face {
                DonutFace::Front => DonutFace::Back,
                DonutFace::Back => DonutFace::Front,
            };
            self.hovered = HitZone::Outside;
            self.dirty = true;
            return;
        }
        self.flip_started_at = Some(Instant::now());
        self.flip_swapped = false;
        self.dirty = true;
    }

    pub fn flip_from_wheel(&mut self) {
        if !self.config.donut.flip_with_wheel {
            return;
        }
        let now = Instant::now();
        if let Some(last) = self.last_wheel_at
            && now.duration_since(last) < WHEEL_QUIET_MS
        {
            return;
        }
        self.last_wheel_at = Some(now);
        self.flip_face();
    }

    /// Advances active animations and returns the current horizontal flip scale `(0.0..=1.0]`.
    pub fn tick(&mut self) -> f32 {
        let Some(start) = self.flip_started_at else {
            return 1.0;
        };
        let elapsed = start.elapsed();
        let t = (elapsed.as_secs_f32() / FLIP_DURATION.as_secs_f32()).clamp(0.0, 1.0);
        if t >= 0.5 && !self.flip_swapped {
            self.face = match self.face {
                DonutFace::Front => DonutFace::Back,
                DonutFace::Back => DonutFace::Front,
            };
            self.hovered = HitZone::Outside;
            self.flip_swapped = true;
        }
        self.dirty = true;
        if t >= 1.0 {
            self.flip_started_at = None;
            self.flip_swapped = false;
            return 1.0;
        }
        flip_scale_x(t)
    }

    pub fn is_animating(&self) -> bool {
        self.flip_started_at.is_some()
    }

    pub fn cancel(&mut self) {
        self.selection = Some(DonutSelection::cancelled());
    }

    /// Activates the slice currently under the pointer (or cancels on hub/outside release).
    pub fn commit_at_pointer(&mut self) {
        match self.hovered {
            HitZone::Slice(idx) => {
                let slices = self.active_slices();
                if let Some(preset) = slices.get(idx) {
                    if preset.is_group() {
                        self.active_group = Some(preset.clone());
                        self.hovered = HitZone::Outside;
                        self.dirty = true;
                        return;
                    }
                    self.selection = Some(DonutSelection {
                        cancelled: false,
                        preset_id: Some(preset.id.clone()),
                        label: Some(preset.label.clone()),
                        target_format: Some(preset.target_format.clone()),
                        files: self.files.clone(),
                    });
                } else {
                    self.cancel();
                }
            }
            HitZone::Hub => {
                if self.active_group.is_some() {
                    self.active_group = None;
                    self.hovered = HitZone::Outside;
                    self.dirty = true;
                } else {
                    self.cancel();
                }
            }
            HitZone::Outside => self.cancel(),
        }
    }

    pub fn hub_label(&self) -> String {
        if let Some(group) = &self.active_group {
            return group.label.clone();
        }
        if self.files.is_empty() {
            return self.profile_name.clone();
        }
        if self.files.len() == 1 {
            self.profile_name.clone()
        } else {
            format!("{} files", self.files.len())
        }
    }

    pub fn hub_hint(&self) -> Option<&'static str> {
        if self.active_group.is_some() {
            return Some("Hub: back");
        }
        if self.has_back_face() {
            return Some(match self.face {
                DonutFace::Front => "Tab: more",
                DonutFace::Back => "Tab: front",
            });
        }
        Some("Esc: close")
    }
}

/// Parses a `text/uri-list` drag-and-drop payload into local `PathBuf`s.
pub fn parse_uri_list(payload: &str) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    for line in payload.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("file://") {
            let path_str = if let Some(after_host) = rest.strip_prefix("localhost/") {
                format!("/{after_host}")
            } else if rest.starts_with('/') {
                rest.to_string()
            } else {
                continue;
            };
            paths.push(PathBuf::from(percent_decode(&path_str)));
        }
    }
    paths
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(val) = u8::from_str_radix(&input[i + 1..i + 3], 16)
        {
            out.push(val);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_uri_list_with_comments_and_spaces() {
        let raw = "# comment\r\nfile:///home/user/My%20Photo.png\r\nfile://localhost/tmp/a%23b.jpg\r\nhttps://example.com/skip\r\n";
        let paths = parse_uri_list(raw);
        assert_eq!(
            paths,
            vec![
                PathBuf::from("/home/user/My Photo.png"),
                PathBuf::from("/tmp/a#b.jpg"),
            ]
        );
    }

    #[test]
    fn flips_faces_and_selects_preset_under_pointer() {
        let mut cfg = Config::embedded_default();
        cfg.general.reduce_motion = true;
        let mut state = DonutState::new(cfg, vec![PathBuf::from("photo.png")], false);
        assert_eq!(state.face, DonutFace::Front);
        assert!(state.has_back_face());
        // Source's own format (`png`) is hidden so every slice is a real conversion.
        assert!(state.front_slices.iter().all(|p| p.target_format != "png"));

        state.flip_face();
        assert_eq!(state.face, DonutFace::Back);
        state.flip_face();
        assert_eq!(state.face, DonutFace::Front);

        let half = state.canvas_size() as f32 * 0.5;
        // 12 o'clock selects slice 0 (`JPG` for a `.png` input).
        state.update_pointer(half, half - 100.0);
        state.commit_at_pointer();
        let sel = state.selection.unwrap();
        assert!(!sel.cancelled);
        assert_eq!(sel.target_format.as_deref(), Some("jpg"));
    }

    #[test]
    fn hides_merge_pdf_for_single_pdf() {
        let cfg = Config::embedded_default();
        let single = DonutState::new(cfg.clone(), vec![PathBuf::from("doc.pdf")], false);
        assert!(single.front_slices.iter().all(|p| p.id != "pdf-merge"));
        let multi = DonutState::new(
            cfg,
            vec![PathBuf::from("a.pdf"), PathBuf::from("b.pdf")],
            false,
        );
        assert!(multi.front_slices.iter().any(|p| p.id == "pdf-merge"));
    }
}
