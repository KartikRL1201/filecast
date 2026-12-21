use crate::presets::{MAX_GROUP_MEMBERS, OutputRule, Preset, ToolbarProfile};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use thiserror::Error;

pub const DEFAULT_CONFIG_TOML: &str = include_str!("../../../config/default.toml");

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("failed to read config at {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("failed to parse config TOML: {0}")]
    Parse(#[from] toml::de::Error),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GeneralConfig {
    #[serde(default)]
    pub engine_priority: Vec<String>,
    #[serde(default)]
    pub reduce_motion: bool,
}

impl Default for GeneralConfig {
    fn default() -> Self {
        Self {
            engine_priority: vec![
                "image-rs".into(),
                "svg-resvg".into(),
                "archive-rs".into(),
                "data-rs".into(),
                "text-rs".into(),
                "pdf-lopdf".into(),
                "magick".into(),
                "ffmpeg".into(),
                "7z".into(),
            ],
            reduce_motion: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DonutConfig {
    #[serde(default = "default_inner_radius")]
    pub inner_radius: f32,
    #[serde(default = "default_outer_radius")]
    pub outer_radius: f32,
    #[serde(default = "default_gap_deg")]
    pub slice_gap_deg: f32,
    #[serde(default = "default_true")]
    pub flip_with_wheel: bool,
    #[serde(default = "default_opacity")]
    pub opacity: f32,
}

fn default_inner_radius() -> f32 {
    56.0
}
fn default_outer_radius() -> f32 {
    152.0
}
fn default_gap_deg() -> f32 {
    2.0
}
fn default_true() -> bool {
    true
}
fn default_opacity() -> f32 {
    0.94
}

impl Default for DonutConfig {
    fn default() -> Self {
        Self {
            inner_radius: default_inner_radius(),
            outer_radius: default_outer_radius(),
            slice_gap_deg: default_gap_deg(),
            flip_with_wheel: true,
            opacity: default_opacity(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TriggerConfig {
    #[serde(default = "default_modifiers")]
    pub modifiers: Vec<String>,
    #[serde(default = "default_drag_threshold")]
    pub drag_threshold_px: u32,
    #[serde(default = "default_true")]
    pub allow_late_modifier: bool,
    #[serde(default)]
    pub excluded_apps: Vec<String>,
}

fn default_modifiers() -> Vec<String> {
    vec!["Ctrl".into()]
}
fn default_drag_threshold() -> u32 {
    14
}

impl Default for TriggerConfig {
    fn default() -> Self {
        Self {
            modifiers: default_modifiers(),
            drag_threshold_px: default_drag_threshold(),
            allow_late_modifier: true,
            excluded_apps: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WatchRule {
    pub dir: PathBuf,
    pub target_format: String,
    #[serde(default)]
    pub extensions: Vec<String>,
    #[serde(default)]
    pub quality: Option<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Config {
    #[serde(default)]
    pub general: GeneralConfig,
    #[serde(default)]
    pub output: OutputRule,
    #[serde(default)]
    pub donut: DonutConfig,
    #[serde(default)]
    pub trigger: TriggerConfig,
    #[serde(default)]
    pub watch: Vec<WatchRule>,
    #[serde(default)]
    pub presets: Vec<Preset>,
    #[serde(default)]
    pub profiles: Vec<ToolbarProfile>,
}

impl Config {
    pub fn embedded_default() -> Self {
        let mut cfg: Config =
            toml::from_str(DEFAULT_CONFIG_TOML).expect("embedded default.toml must be valid");
        cfg.sanitize();
        cfg
    }

    pub fn load_from(path: &Path) -> Result<Self, ConfigError> {
        let raw = fs::read_to_string(path).map_err(|source| ConfigError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        let mut cfg: Config = toml::from_str(&raw)?;
        cfg.sanitize();
        Ok(cfg)
    }

    pub fn load_or_default(path: Option<&Path>) -> Result<Self, ConfigError> {
        let target = path.map(PathBuf::from).or_else(default_config_path);
        match target {
            Some(p) if p.exists() => Self::load_from(&p),
            _ => Ok(Self::embedded_default()),
        }
    }

    /// Cleans up invalid group references (missing, duplicate, nested, or >6 members) and clamps
    /// donut dimensions so UI rendering never panics on hand-edited configs.
    pub fn sanitize(&mut self) {
        self.donut.inner_radius = self.donut.inner_radius.max(16.0);
        self.donut.outer_radius = self.donut.outer_radius.max(self.donut.inner_radius + 32.0);
        self.donut.opacity = self.donut.opacity.clamp(0.2, 1.0);

        let non_group_ids: HashSet<String> = self
            .presets
            .iter()
            .filter(|p| !p.is_group())
            .map(|p| p.id.clone())
            .collect();

        for preset in &mut self.presets {
            if preset.group_members.is_empty() {
                continue;
            }
            let mut seen = HashSet::new();
            preset.group_members.retain(|id| {
                non_group_ids.contains(id) && id != &preset.id && seen.insert(id.clone())
            });
            preset.group_members.truncate(MAX_GROUP_MEMBERS);
        }
    }

    pub fn preset_by_id(&self, id: &str) -> Option<&Preset> {
        self.presets.iter().find(|p| p.id == id)
    }
}

pub fn default_config_path() -> Option<PathBuf> {
    if let Ok(xdg) = env::var("XDG_CONFIG_HOME")
        && !xdg.is_empty()
    {
        return Some(PathBuf::from(xdg).join("filecast").join("config.toml"));
    }
    env::var("HOME")
        .ok()
        .filter(|h| !h.is_empty())
        .map(|h| PathBuf::from(h).join(".config").join("filecast").join("config.toml"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_default_toml_parses_cleanly() {
        let cfg = Config::embedded_default();
        assert!(!cfg.presets.is_empty());
        assert!(!cfg.profiles.is_empty());
        assert!(cfg.preset_by_id("img-webp").is_some());
    }

    #[test]
    fn sanitize_strips_nested_duplicate_and_excess_group_members() {
        let mut cfg = Config {
            presets: vec![
                Preset {
                    id: "g".into(),
                    label: "Group".into(),
                    target_format: String::new(),
                    quality: None,
                    resize_width: None,
                    resize_height: None,
                    dpi: None,
                    grayscale: false,
                    combine: false,
                    group_members: vec![
                        "a".into(),
                        "a".into(),
                        "g2".into(),
                        "missing".into(),
                        "b".into(),
                        "c".into(),
                        "d".into(),
                        "e".into(),
                        "f".into(),
                        "h".into(),
                    ],
                    output: None,
                },
                Preset {
                    id: "g2".into(),
                    label: "Nested".into(),
                    target_format: String::new(),
                    quality: None,
                    resize_width: None,
                    resize_height: None,
                    dpi: None,
                    grayscale: false,
                    combine: false,
                    group_members: vec!["a".into()],
                    output: None,
                },
            ],
            ..Default::default()
        };

        for id in ["a", "b", "c", "d", "e", "f", "h"] {
            cfg.presets.push(Preset {
                id: id.into(),
                label: id.into(),
                target_format: "png".into(),
                quality: None,
                resize_width: None,
                resize_height: None,
                dpi: None,
                grayscale: false,
                combine: false,
                group_members: vec![],
                output: None,
            });
        }

        cfg.sanitize();
        let g = cfg.preset_by_id("g").unwrap();
        assert_eq!(g.group_members, vec!["a", "b", "c", "d", "e", "f"]);
    }
}
