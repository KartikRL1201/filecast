use crate::planner::ConversionEdge;
use crate::presets::OutputRule;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ConversionError {
    #[error("no conversion route found from '{from}' to '{to}'")]
    NoRoute { from: String, to: String },
    #[error("engine '{engine}' is not available")]
    EngineUnavailable { engine: String },
    #[error("unsupported conversion: {0}")]
    Unsupported(String),
    #[error("input file not found: {0}")]
    InputNotFound(PathBuf),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("conversion failed: {0}")]
    Failed(String),
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ConversionOptions {
    pub quality: Option<u8>,
    pub resize_width: Option<u32>,
    pub resize_height: Option<u32>,
    pub dpi: Option<u32>,
    pub grayscale: bool,
    pub page_range: Option<String>,
    pub combine: bool,
}

#[derive(Debug, Clone)]
pub struct ConversionContext<'a> {
    pub input: &'a PathBuf,
    pub inputs: &'a [PathBuf],
    pub output: &'a PathBuf,
    pub from: &'a str,
    pub to: &'a str,
    pub options: &'a ConversionOptions,
}

pub trait Converter: Send + Sync {
    fn id(&self) -> &'static str;
    fn description(&self) -> &'static str;
    fn is_available(&self) -> bool;
    fn max_concurrency(&self) -> usize {
        2
    }
    fn edges(&self) -> &[ConversionEdge];
    fn convert(&self, ctx: &ConversionContext<'_>) -> Result<Vec<PathBuf>, ConversionError>;
}

/// Serializable job description accepted by `filecast worker` over stdin.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobRequest {
    pub inputs: Vec<PathBuf>,
    pub target_format: String,
    #[serde(default)]
    pub options: ConversionOptions,
    #[serde(default)]
    pub output: OutputRule,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileOutcome {
    pub input: PathBuf,
    pub outputs: Vec<PathBuf>,
    pub route: Vec<String>,
    pub skipped: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobResult {
    pub outcomes: Vec<FileOutcome>,
}
