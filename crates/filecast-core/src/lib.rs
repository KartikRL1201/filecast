pub mod config;
pub mod donut_math;
pub mod formats;
pub mod job;
pub mod output;
pub mod planner;
pub mod presets;

pub use config::{Config, DonutConfig, GeneralConfig, TriggerConfig, default_config_path};
pub use donut_math::{DonutLayout, HitZone, SliceArc, hit_test, slice_arcs};
pub use formats::{FileFormat, FormatCategory, FormatRegistry, detect_format, sniff_format};
pub use job::{
    ConversionContext, ConversionError, ConversionOptions, Converter, FileOutcome, JobRequest,
    JobResult,
};
pub use output::{OutputPathResolver, ResolvedOutput};
pub use planner::{ConversionEdge, EdgeFlags, MAX_STEPS, Route, RoutePlanner, RouteStep};
pub use presets::{
    ConflictPolicy, FolderMode, OutputRule, Preset, ToolbarProfile, select_profile,
};
