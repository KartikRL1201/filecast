use crate::archive::ArchiveConverter;
use crate::cad_vector::{CadVectorConverter, DwgConverter};
use crate::containers::ContainerConverter;
use crate::data::DataConverter;
use crate::external::{FfmpegConverter, MagickConverter, SevenZipConverter};
use crate::external_extra::{
    CalibreConverter, ExifToolConverter, GhostscriptConverter, LibreOfficeConverter,
    PandocConverter, PopplerConverter, RhwpConverter, TesseractConverter, WeasyPrintConverter,
    WhisperConverter,
};
use crate::fonts::FontConverter;
use crate::geo::GeoConverter;
use crate::image_rs::ImageRsConverter;
use crate::installer::find_managed_binary;
use crate::midi::MidiConverter;
use crate::model3d::Model3dConverter;
use crate::office_ooxml::OfficeOoxmlConverter;
use crate::outlook::{MsgConverter, PstConverter};
use crate::palettes::PaletteConverter;
use crate::pdf_lopdf::{PdfLopdfConverter, merge_pdfs};
use crate::pdf_tables::PdfTablesConverter;
use crate::records::RecordsConverter;
use crate::subtitles::SubtitleConverter;
use crate::svg::SvgResvgConverter;
use crate::text::TextConverter;
use filecast_core::formats::{FORMAT_FOLDER, FormatCategory, FormatRegistry, detect_format};
use filecast_core::job::{
    ConversionContext, ConversionError, ConversionOptions, Converter, FileOutcome, JobRequest,
    JobResult,
};
use filecast_core::output::{OutputPathResolver, ResolvedOutput};
use filecast_core::planner::{PlanRequest, Route, RoutePlanner};
use std::env;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

/// Looks up an executable in FileCast's managed engines directory, then on `$PATH`.
pub fn find_in_path(binary: &str) -> Option<PathBuf> {
    if let Some(managed) = find_managed_binary(binary) {
        return Some(managed);
    }
    let path_var = env::var_os("PATH")?;
    for dir in env::split_paths(&path_var) {
        let candidate = dir.join(binary);
        if candidate.is_file() {
            if let Ok(meta) = fs::metadata(&candidate)
                && meta.permissions().mode() & 0o111 != 0
            {
                return Some(candidate);
            }
        }
    }
    None
}

/// Returns the user-private temporary work root (`~/.cache/filecast/work`, mode `0700`).
/// Avoids world-readable `/tmp` for intermediate conversion files.
pub fn work_root() -> std::io::Result<PathBuf> {
    let base = env::var_os("XDG_CACHE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .unwrap_or_else(env::temp_dir);

    let root = base.join("filecast").join("work");
    if !root.exists() {
        fs::create_dir_all(&root)?;
        let _ = fs::set_permissions(&root, fs::Permissions::from_mode(0o700));
    }
    Ok(root)
}

fn new_job_workdir() -> std::io::Result<PathBuf> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = work_root()?.join(format!("job-{}-{}", std::process::id(), nanos));
    fs::create_dir_all(&dir)?;
    let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
    Ok(dir)
}

pub struct EngineRegistry {
    converters: Vec<Arc<dyn Converter>>,
}

impl EngineRegistry {
    pub fn with_defaults() -> Self {
        let converters: Vec<Arc<dyn Converter>> = vec![
            Arc::new(ImageRsConverter::new()),
            Arc::new(SvgResvgConverter::new()),
            Arc::new(ArchiveConverter::new()),
            Arc::new(ContainerConverter::new()),
            Arc::new(DataConverter::new()),
            Arc::new(RecordsConverter::new()),
            Arc::new(GeoConverter::new()),
            Arc::new(Model3dConverter::new()),
            Arc::new(CadVectorConverter::new()),
            Arc::new(DwgConverter::detect()),
            Arc::new(FontConverter::new()),
            Arc::new(MidiConverter::new()),
            Arc::new(MsgConverter::new()),
            Arc::new(PstConverter::detect()),
            Arc::new(PaletteConverter::new()),
            Arc::new(SubtitleConverter::new()),
            Arc::new(TextConverter::new()),
            Arc::new(OfficeOoxmlConverter::new()),
            Arc::new(PdfLopdfConverter::new()),
            Arc::new(PdfTablesConverter::detect()),
            Arc::new(PopplerConverter::detect()),
            Arc::new(MagickConverter::detect()),
            Arc::new(FfmpegConverter::detect()),
            Arc::new(GhostscriptConverter::detect()),
            Arc::new(LibreOfficeConverter::detect()),
            Arc::new(PandocConverter::detect()),
            Arc::new(CalibreConverter::detect()),
            Arc::new(RhwpConverter::detect()),
            Arc::new(WeasyPrintConverter::detect()),
            Arc::new(TesseractConverter::detect()),
            Arc::new(WhisperConverter::detect()),
            Arc::new(ExifToolConverter::detect()),
            Arc::new(SevenZipConverter::detect()),
        ];
        Self { converters }
    }

    pub fn all(&self) -> &[Arc<dyn Converter>] {
        &self.converters
    }

    pub fn by_id(&self, id: &str) -> Option<&Arc<dyn Converter>> {
        self.converters.iter().find(|c| c.id() == id)
    }

    pub fn planner(&self, priority: &[String]) -> RoutePlanner {
        let available: Vec<(&str, &[filecast_core::ConversionEdge])> = self
            .converters
            .iter()
            .filter(|c| c.is_available())
            .map(|c| (c.id(), c.edges()))
            .collect();
        RoutePlanner::new(available, priority)
    }

    pub fn execute_job(&self, req: &JobRequest, priority: &[String]) -> JobResult {
        let target_fmt = FormatRegistry::resolve(&req.target_format)
            .map(|f| f.id)
            .unwrap_or_else(|| req.target_format.as_str());
        let target_ext = FormatRegistry::by_id(target_fmt)
            .map(|f| if f.id == FORMAT_FOLDER { "" } else { f.primary_extension() })
            .unwrap_or(target_fmt);

        let planner = self.planner(priority);
        let mut resolver = OutputPathResolver::new();
        let mut outcomes = Vec::new();

        // Special combine paths (multiple inputs -> single output).
        if req.options.combine && !req.inputs.is_empty() {
            let outcome = self.run_combine(req, target_fmt, target_ext, &mut resolver);
            outcomes.push(outcome);
            return JobResult { outcomes };
        }

        for input in &req.inputs {
            outcomes.push(self.run_single(input, target_fmt, target_ext, &req.options, &req.output, &planner, &mut resolver));
        }

        JobResult { outcomes }
    }

    fn run_combine(
        &self,
        req: &JobRequest,
        target_fmt: &str,
        target_ext: &str,
        resolver: &mut OutputPathResolver,
    ) -> FileOutcome {
        let anchor = &req.inputs[0];
        let resolved = match resolver.resolve(anchor, target_ext, &req.output) {
            Ok(r) => r,
            Err(e) => {
                return FileOutcome {
                    input: anchor.clone(),
                    outputs: vec![],
                    route: vec![],
                    skipped: false,
                    error: Some(e.to_string()),
                };
            }
        };

        let out_path = match resolved {
            ResolvedOutput::Skip { path } => {
                return FileOutcome {
                    input: anchor.clone(),
                    outputs: vec![path],
                    route: vec![],
                    skipped: true,
                    error: None,
                };
            }
            ResolvedOutput::Write { path, .. } => path,
        };

        if target_fmt == "pdf" {
            return match merge_pdfs(&req.inputs, &out_path) {
                Ok(()) => FileOutcome {
                    input: anchor.clone(),
                    outputs: vec![out_path],
                    route: vec!["pdf-lopdf (merge)".into()],
                    skipped: false,
                    error: None,
                },
                Err(e) => {
                    resolver.rollback();
                    FileOutcome {
                        input: anchor.clone(),
                        outputs: vec![],
                        route: vec!["pdf-lopdf (merge)".into()],
                        skipped: false,
                        error: Some(e.to_string()),
                    }
                }
            };
        }

        if matches!(target_fmt, "zip" | "tar" | "tar.gz" | "tar.zst") {
            let ctx = ConversionContext {
                input: anchor,
                inputs: &req.inputs,
                output: &out_path,
                from: "files",
                to: target_fmt,
                options: &req.options,
            };
            let engine = ArchiveConverter::new();
            return match engine.convert(&ctx) {
                Ok(outputs) => FileOutcome {
                    input: anchor.clone(),
                    outputs,
                    route: vec![format!("archive-rs (pack -> {target_fmt})")],
                    skipped: false,
                    error: None,
                },
                Err(e) => {
                    resolver.rollback();
                    FileOutcome {
                        input: anchor.clone(),
                        outputs: vec![],
                        route: vec![format!("archive-rs (pack -> {target_fmt})")],
                        skipped: false,
                        error: Some(e.to_string()),
                    }
                }
            };
        }

        FileOutcome {
            input: anchor.clone(),
            outputs: vec![],
            route: vec![],
            skipped: false,
            error: Some(format!("combine is not supported for target format '{target_fmt}'")),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn run_single(
        &self,
        input: &Path,
        target_fmt: &str,
        target_ext: &str,
        options: &ConversionOptions,
        output_rule: &filecast_core::OutputRule,
        planner: &RoutePlanner,
        resolver: &mut OutputPathResolver,
    ) -> FileOutcome {
        if !input.exists() {
            return FileOutcome {
                input: input.to_path_buf(),
                outputs: vec![],
                route: vec![],
                skipped: false,
                error: Some(ConversionError::InputNotFound(input.to_path_buf()).to_string()),
            };
        }

        let Some(src_fmt) = detect_format(input) else {
            return FileOutcome {
                input: input.to_path_buf(),
                outputs: vec![],
                route: vec![],
                skipped: false,
                error: Some(format!("could not detect format for {}", input.display())),
            };
        };

        let route: Route = if matches!(target_fmt, "zip" | "tar" | "tar.gz" | "tar.zst")
            && src_fmt.category != FormatCategory::Archive
        {
            // Direct single-file/folder archive packing.
            Route {
                steps: vec![filecast_core::RouteStep {
                    engine_id: "archive-rs".into(),
                    from: src_fmt.id.into(),
                    to: target_fmt.into(),
                    edge_cost: 10,
                    total_step_cost: 10,
                }],
                total_cost: 10,
            }
        } else {
            let plan_req = PlanRequest {
                source_is_image: src_fmt.category == FormatCategory::Image,
                ..Default::default()
            };
            match planner.plan(src_fmt.id, target_fmt, plan_req) {
                Some(r) => r,
                None => {
                    return FileOutcome {
                        input: input.to_path_buf(),
                        outputs: vec![],
                        route: vec![],
                        skipped: false,
                        error: Some(
                            ConversionError::NoRoute {
                                from: src_fmt.id.into(),
                                to: target_fmt.into(),
                            }
                            .to_string(),
                        ),
                    };
                }
            }
        };

        let route_desc: Vec<String> = route
            .steps
            .iter()
            .map(|s| format!("{} -> {} ({})", s.from, s.to, s.engine_id))
            .collect();

        let resolved = match resolver.resolve(input, target_ext, output_rule) {
            Ok(r) => r,
            Err(e) => {
                return FileOutcome {
                    input: input.to_path_buf(),
                    outputs: vec![],
                    route: route_desc,
                    skipped: false,
                    error: Some(e.to_string()),
                };
            }
        };

        let final_out = match resolved {
            ResolvedOutput::Skip { path } => {
                return FileOutcome {
                    input: input.to_path_buf(),
                    outputs: vec![path],
                    route: route_desc,
                    skipped: true,
                    error: None,
                };
            }
            ResolvedOutput::Write { path, .. } => path,
        };

        let temp_dir = if route.steps.len() > 1 {
            match new_job_workdir() {
                Ok(d) => Some(d),
                Err(e) => {
                    return FileOutcome {
                        input: input.to_path_buf(),
                        outputs: vec![],
                        route: route_desc,
                        skipped: false,
                        error: Some(e.to_string()),
                    };
                }
            }
        } else {
            None
        };

        let mut current_in = input.to_path_buf();
        let mut last_outputs = Vec::new();
        let last_idx = route.steps.len() - 1;

        for (i, step) in route.steps.iter().enumerate() {
            let Some(engine) = self.by_id(&step.engine_id) else {
                if let Some(d) = &temp_dir {
                    let _ = fs::remove_dir_all(d);
                }
                resolver.rollback();
                return FileOutcome {
                    input: input.to_path_buf(),
                    outputs: vec![],
                    route: route_desc,
                    skipped: false,
                    error: Some(
                        ConversionError::EngineUnavailable {
                            engine: step.engine_id.clone(),
                        }
                        .to_string(),
                    ),
                };
            };

            let step_out = if i == last_idx {
                final_out.clone()
            } else {
                let ext = FormatRegistry::by_id(&step.to)
                    .map(|f| f.primary_extension())
                    .unwrap_or(&step.to);
                temp_dir.as_ref().unwrap().join(format!("step_{i}.{ext}"))
            };

            let step_inputs = vec![current_in.clone()];
            let ctx = ConversionContext {
                input: &current_in,
                inputs: &step_inputs,
                output: &step_out,
                from: &step.from,
                to: &step.to,
                options,
            };

            match engine.convert(&ctx) {
                Ok(outputs) => {
                    if i == last_idx {
                        last_outputs = outputs;
                    } else if let Some(first) = outputs.into_iter().next() {
                        current_in = first;
                    } else {
                        current_in = step_out;
                    }
                }
                Err(e) => {
                    if let Some(d) = &temp_dir {
                        let _ = fs::remove_dir_all(d);
                    }
                    resolver.rollback();
                    return FileOutcome {
                        input: input.to_path_buf(),
                        outputs: vec![],
                        route: route_desc,
                        skipped: false,
                        error: Some(e.to_string()),
                    };
                }
            }
        }

        if let Some(d) = &temp_dir {
            let _ = fs::remove_dir_all(d);
        }

        FileOutcome {
            input: input.to_path_buf(),
            outputs: last_outputs,
            route: route_desc,
            skipped: false,
            error: None,
        }
    }
}
