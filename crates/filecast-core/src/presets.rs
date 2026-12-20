use crate::formats::{FileFormat, FormatCategory};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const MAX_GROUP_MEMBERS: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FolderMode {
    #[default]
    NextToSource,
    Subfolder,
    Fixed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ConflictPolicy {
    #[default]
    Rename,
    Skip,
    Overwrite,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OutputRule {
    #[serde(default)]
    pub folder_mode: FolderMode,
    #[serde(default = "default_subfolder")]
    pub subfolder_name: String,
    #[serde(default)]
    pub fixed_dir: Option<PathBuf>,
    #[serde(default = "default_template")]
    pub filename_template: String,
    #[serde(default)]
    pub conflict_policy: ConflictPolicy,
    #[serde(default)]
    pub replace_original: bool,
}

fn default_subfolder() -> String {
    "converted".to_string()
}

fn default_template() -> String {
    "{name}.{ext}".to_string()
}

impl Default for OutputRule {
    fn default() -> Self {
        Self {
            folder_mode: FolderMode::NextToSource,
            subfolder_name: default_subfolder(),
            fixed_dir: None,
            filename_template: default_template(),
            conflict_policy: ConflictPolicy::Rename,
            replace_original: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Preset {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub target_format: String,
    #[serde(default)]
    pub quality: Option<u8>,
    #[serde(default)]
    pub resize_width: Option<u32>,
    #[serde(default)]
    pub resize_height: Option<u32>,
    #[serde(default)]
    pub dpi: Option<u32>,
    #[serde(default)]
    pub grayscale: bool,
    /// When true, combines multiple input files into one output (e.g., ZIP, merge PDF).
    #[serde(default)]
    pub combine: bool,
    /// If non-empty, this slice is a group opening up to 6 non-group preset IDs.
    #[serde(default)]
    pub group_members: Vec<String>,
    #[serde(default)]
    pub output: Option<OutputRule>,
}

impl Preset {
    pub fn is_group(&self) -> bool {
        !self.group_members.is_empty()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolbarProfile {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub categories: Vec<FormatCategory>,
    #[serde(default)]
    pub extensions: Vec<String>,
    #[serde(default)]
    pub mixed: bool,
    #[serde(default)]
    pub front_presets: Vec<String>,
    #[serde(default)]
    pub back_presets: Vec<String>,
}

impl ToolbarProfile {
    fn matches_format(&self, fmt: &FileFormat) -> bool {
        if !self.extensions.is_empty()
            && self
                .extensions
                .iter()
                .any(|e| e.eq_ignore_ascii_case(fmt.id) || fmt.extensions.iter().any(|x| e.eq_ignore_ascii_case(x)))
        {
            return true;
        }
        self.categories.contains(&fmt.category)
    }
}

/// Picks the best donut profile for a set of detected input formats.
///
/// Matches specific extension profiles first, then category profiles, and finally falls back to
/// the `mixed` profile when files span multiple types.
pub fn select_profile<'a>(
    profiles: &'a [ToolbarProfile],
    formats: &[&FileFormat],
) -> Option<&'a ToolbarProfile> {
    if formats.is_empty() {
        return profiles.iter().find(|p| p.mixed);
    }

    // 1. Exact extension match for every file (e.g., PDF overrides generic Document).
    if let Some(p) = profiles.iter().find(|p| {
        !p.mixed
            && !p.extensions.is_empty()
            && formats.iter().all(|f| {
                p.extensions
                    .iter()
                    .any(|e| e.eq_ignore_ascii_case(f.id) || f.extensions.iter().any(|x| e.eq_ignore_ascii_case(x)))
            })
    }) {
        return Some(p);
    }

    // 2. Normal category profile matching every file.
    if let Some(p) = profiles
        .iter()
        .find(|p| !p.mixed && formats.iter().all(|f| p.matches_format(f)))
    {
        return Some(p);
    }

    // 3. Mixed-selection profile covering all files, else catch-all mixed profile.
    profiles
        .iter()
        .find(|p| p.mixed && !p.extensions.is_empty() && formats.iter().all(|f| p.matches_format(f)))
        .or_else(|| profiles.iter().find(|p| p.mixed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formats::FormatRegistry;

    #[test]
    fn selects_extension_category_and_mixed_profiles() {
        let profiles = vec![
            ToolbarProfile {
                id: "images".into(),
                name: "Images".into(),
                categories: vec![FormatCategory::Image, FormatCategory::Vector],
                extensions: vec![],
                mixed: false,
                front_presets: vec!["img-png".into()],
                back_presets: vec![],
            },
            ToolbarProfile {
                id: "pdf".into(),
                name: "PDF".into(),
                categories: vec![],
                extensions: vec!["pdf".into()],
                mixed: false,
                front_presets: vec!["pdf-merge".into()],
                back_presets: vec![],
            },
            ToolbarProfile {
                id: "mixed".into(),
                name: "Mixed".into(),
                categories: vec![],
                extensions: vec![],
                mixed: true,
                front_presets: vec!["arc-zip".into()],
                back_presets: vec![],
            },
        ];

        let png = FormatRegistry::by_id("png").unwrap();
        let svg = FormatRegistry::by_id("svg").unwrap();
        let pdf = FormatRegistry::by_id("pdf").unwrap();

        assert_eq!(select_profile(&profiles, &[png, svg]).unwrap().id, "images");
        assert_eq!(select_profile(&profiles, &[pdf]).unwrap().id, "pdf");
        assert_eq!(select_profile(&profiles, &[png, pdf]).unwrap().id, "mixed");
    }
}
