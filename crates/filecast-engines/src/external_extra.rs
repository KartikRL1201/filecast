use crate::runner::{find_in_path, work_root};
use filecast_core::job::{ConversionContext, ConversionError, Converter};
use filecast_core::planner::{ConversionEdge, EdgeFlags};
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

fn run_cmd(bin: &PathBuf, args: &[String]) -> Result<(), ConversionError> {
    let out = Command::new(bin)
        .args(args)
        .output()
        .map_err(|e| ConversionError::Failed(format!("failed to spawn {}: {e}", bin.display())))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let msg = stderr.trim();
        return Err(ConversionError::Failed(format!(
            "{} exited with {}: {}",
            bin.display(),
            out.status,
            if msg.is_empty() { "unknown error" } else { msg }
        )));
    }
    Ok(())
}

fn unique_temp_dir(prefix: &str) -> Result<PathBuf, ConversionError> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = work_root()?.join(format!("{prefix}-{}-{}", std::process::id(), nanos));
    fs::create_dir_all(&dir)?;
    Ok(dir)
}

// --- LibreOffice ---

const LO_DOCS_IN: &[&str] = &[
    "doc", "docx", "docm", "dotm", "dotx", "dot", "odt", "fodt", "ott", "rtf", "wps", "wpd", "abw",
    "lwp", "sdw", "cwk", "mcw", "602", "psw", "pub", "pages", "html", "txt",
];
const LO_DOCS_OUT: &[&str] = &["pdf", "docx", "odt", "fodt", "ott", "rtf", "html", "txt"];
const LO_SHEETS_IN: &[&str] = &[
    "xls", "xlsx", "xlsm", "xltx", "xlt", "xlsb", "ods", "ots", "fods", "csv", "tsv", "et", "sdc",
    "numbers",
];
const LO_SHEETS_OUT: &[&str] = &["pdf", "xlsx", "xlt", "ods", "ots", "fods", "csv", "html"];
const LO_SLIDES_IN: &[&str] = &[
    "ppt", "pptx", "pptm", "potm", "potx", "ppsm", "ppsx", "odp", "otp", "fodp", "key", "dps",
    "sda",
];
const LO_SLIDES_OUT: &[&str] = &["pdf", "pptx", "odp", "otp", "fodp"];
const LO_VEC_IN: &[&str] = &["odg", "fodg", "vsd", "cdr", "cgm", "emf", "wmf"];
const LO_VEC_OUT: &[&str] = &["pdf", "svg", "png"];

pub struct LibreOfficeConverter {
    bin: Option<PathBuf>,
    edges: Vec<ConversionEdge>,
}

impl LibreOfficeConverter {
    pub fn detect() -> Self {
        Self {
            bin: find_in_path("libreoffice").or_else(|| find_in_path("soffice")),
            edges: lo_edges().to_vec(),
        }
    }
}

fn lo_edges() -> &'static [ConversionEdge] {
    static EDGES: OnceLock<Vec<ConversionEdge>> = OnceLock::new();
    EDGES.get_or_init(|| {
        let mut out = Vec::new();
        for (ins, outs) in [
            (LO_DOCS_IN, LO_DOCS_OUT),
            (LO_SHEETS_IN, LO_SHEETS_OUT),
            (LO_SLIDES_IN, LO_SLIDES_OUT),
            (LO_VEC_IN, LO_VEC_OUT),
        ] {
            for &f in ins {
                for &t in outs {
                    if f != t {
                        out.push(ConversionEdge::new(f, t, 22));
                    }
                }
            }
        }
        for t in ["docx", "odt", "rtf", "html"] {
            out.push(ConversionEdge::new("pdf", t, 14));
        }
        for t in ["pptx", "odp"] {
            out.push(ConversionEdge::new("pdf", t, 15));
        }
        out
    })
}

impl Converter for LibreOfficeConverter {
    fn id(&self) -> &'static str {
        "libreoffice"
    }

    fn description(&self) -> &'static str {
        "External Office/ODF/Pages/Numbers/Keynote converter (LibreOffice headless)"
    }

    fn is_available(&self) -> bool {
        self.bin.is_some()
    }

    fn max_concurrency(&self) -> usize {
        // LibreOffice headless runs safest serialized.
        1
    }

    fn edges(&self) -> &[ConversionEdge] {
        &self.edges
    }

    fn convert(&self, ctx: &ConversionContext<'_>) -> Result<Vec<PathBuf>, ConversionError> {
        let bin = self
            .bin
            .as_ref()
            .ok_or_else(|| ConversionError::EngineUnavailable {
                engine: self.id().into(),
            })?;

        let tmp_dir = unique_temp_dir("lo")?;
        let profile_dir = tmp_dir.join("profile");
        let out_dir = tmp_dir.join("out");
        fs::create_dir_all(&profile_dir)?;
        fs::create_dir_all(&out_dir)?;

        let lo_target = if ctx.to == "txt" { "txt:Text" } else { ctx.to };
        let mut args = vec![
            "--headless".into(),
            "--nologo".into(),
            "--nodefault".into(),
            "--norestore".into(),
            format!("-env:UserInstallation=file://{}", profile_dir.display()),
        ];
        // LibreOffice requires explicit import filters to open PDFs as Writer/Impress documents.
        if ctx.from == "pdf" {
            let filter = if matches!(ctx.to, "pptx" | "odp" | "otp" | "fodp") {
                "--infilter=impress_pdf_import"
            } else {
                "--infilter=writer_pdf_import"
            };
            args.push(filter.into());
        }
        args.extend([
            "--convert-to".into(),
            lo_target.into(),
            "--outdir".into(),
            out_dir.to_string_lossy().into_owned(),
            ctx.input.to_string_lossy().into_owned(),
        ]);

        let run_res = run_cmd(bin, &args);
        if let Err(e) = run_res {
            let _ = fs::remove_dir_all(&tmp_dir);
            return Err(e);
        }

        // Locate the converted file written by LibreOffice into `out_dir`.
        let produced = fs::read_dir(&out_dir)?
            .filter_map(|e| e.ok().map(|x| x.path()))
            .find(|p| p.is_file());

        let Some(src) = produced else {
            let _ = fs::remove_dir_all(&tmp_dir);
            return Err(ConversionError::Failed(
                "LibreOffice finished without writing an output file".into(),
            ));
        };

        if let Err(e) = fs::rename(&src, ctx.output) {
            if e.raw_os_error() == Some(18 /* EXDEV */) {
                fs::copy(&src, ctx.output)?;
            } else {
                let _ = fs::remove_dir_all(&tmp_dir);
                return Err(e.into());
            }
        }
        let _ = fs::remove_dir_all(&tmp_dir);
        Ok(vec![ctx.output.clone()])
    }
}

// --- Poppler (fast lossless PDF -> TXT / HTML / SVG) ---

const POPPLER_EDGES: &[ConversionEdge] = &[
    ConversionEdge::new("pdf", "txt", 8),
    ConversionEdge::new("pdf", "html", 10),
    ConversionEdge::new("pdf", "svg", 10),
];

pub struct PopplerConverter {
    pdftotext: Option<PathBuf>,
    pdftohtml: Option<PathBuf>,
    pdftocairo: Option<PathBuf>,
}

impl PopplerConverter {
    pub fn detect() -> Self {
        Self {
            pdftotext: find_in_path("pdftotext"),
            pdftohtml: find_in_path("pdftohtml"),
            pdftocairo: find_in_path("pdftocairo"),
        }
    }
}

impl Converter for PopplerConverter {
    fn id(&self) -> &'static str {
        "poppler"
    }

    fn description(&self) -> &'static str {
        "External lossless multi-page PDF text/HTML/SVG extractor (poppler)"
    }

    fn is_available(&self) -> bool {
        self.pdftotext.is_some() || self.pdftohtml.is_some() || self.pdftocairo.is_some()
    }

    fn max_concurrency(&self) -> usize {
        2
    }

    fn edges(&self) -> &[ConversionEdge] {
        POPPLER_EDGES
    }

    fn convert(&self, ctx: &ConversionContext<'_>) -> Result<Vec<PathBuf>, ConversionError> {
        match ctx.to {
            "txt" => {
                let bin = self.pdftotext.as_ref().ok_or_else(|| {
                    ConversionError::EngineUnavailable {
                        engine: "pdftotext".into(),
                    }
                })?;
                let args = vec![
                    "-layout".into(),
                    ctx.input.to_string_lossy().into_owned(),
                    ctx.output.to_string_lossy().into_owned(),
                ];
                run_cmd(bin, &args)?;
                Ok(vec![ctx.output.clone()])
            }
            "html" => {
                let bin = self.pdftohtml.as_ref().ok_or_else(|| {
                    ConversionError::EngineUnavailable {
                        engine: "pdftohtml".into(),
                    }
                })?;
                let args = vec![
                    "-s".into(),
                    "-noframes".into(),
                    ctx.input.to_string_lossy().into_owned(),
                    ctx.output.to_string_lossy().into_owned(),
                ];
                run_cmd(bin, &args)?;
                Ok(vec![ctx.output.clone()])
            }
            "svg" => {
                let bin = self.pdftocairo.as_ref().ok_or_else(|| {
                    ConversionError::EngineUnavailable {
                        engine: "pdftocairo".into(),
                    }
                })?;
                let args = vec![
                    "-svg".into(),
                    "-f".into(),
                    "1".into(),
                    "-l".into(),
                    "1".into(),
                    ctx.input.to_string_lossy().into_owned(),
                    ctx.output.to_string_lossy().into_owned(),
                ];
                run_cmd(bin, &args)?;
                Ok(vec![ctx.output.clone()])
            }
            other => Err(ConversionError::Unsupported(format!(
                "poppler cannot convert pdf to '{other}'"
            ))),
        }
    }
}

// --- Ghostscript ---

const GS_EDGES: &[ConversionEdge] = &[
    ConversionEdge::new("eps", "pdf", 16),
    ConversionEdge::new("ps", "pdf", 16),
    ConversionEdge::new("eps", "png", 16),
    ConversionEdge::new("ps", "png", 16),
    ConversionEdge::new("pdf", "eps", 18),
    ConversionEdge::new("pdf", "ps", 18),
    ConversionEdge::new("pdf", "png", 14),
    ConversionEdge::new("pdf", "jpg", 14),
    ConversionEdge::new("pdf", "tiff", 14),
    ConversionEdge::new("pdf", "pdf", 15),
];

pub struct GhostscriptConverter {
    bin: Option<PathBuf>,
}

impl GhostscriptConverter {
    pub fn detect() -> Self {
        Self {
            bin: find_in_path("gs"),
        }
    }
}

impl Converter for GhostscriptConverter {
    fn id(&self) -> &'static str {
        "ghostscript"
    }

    fn description(&self) -> &'static str {
        "External PDF/EPS/PS renderer and compressor (Ghostscript)"
    }

    fn is_available(&self) -> bool {
        self.bin.is_some()
    }

    fn max_concurrency(&self) -> usize {
        2
    }

    fn edges(&self) -> &[ConversionEdge] {
        GS_EDGES
    }

    fn convert(&self, ctx: &ConversionContext<'_>) -> Result<Vec<PathBuf>, ConversionError> {
        let bin = self
            .bin
            .as_ref()
            .ok_or_else(|| ConversionError::EngineUnavailable {
                engine: self.id().into(),
            })?;

        let dpi = ctx.options.dpi.unwrap_or(150).clamp(36, 600);
        let mut args = vec![
            "-dSAFER".into(),
            "-dBATCH".into(),
            "-dNOPAUSE".into(),
            "-dQUIET".into(),
        ];

        match ctx.to {
            "pdf" => {
                args.push("-sDEVICE=pdfwrite".into());
                if ctx.from == "pdf" {
                    // Optimize/compress PDF cleanly.
                    args.push("-dCompatibilityLevel=1.5".into());
                    args.push("-dPDFSETTINGS=/ebook".into());
                }
            }
            "eps" => args.push("-sDEVICE=eps2write".into()),
            "ps" => args.push("-sDEVICE=ps2write".into()),
            "png" => {
                args.push("-sDEVICE=png16m".into());
                args.push(format!("-r{dpi}"));
                if ctx.from == "pdf" {
                    args.push("-dFirstPage=1".into());
                    args.push("-dLastPage=1".into());
                }
            }
            "jpg" => {
                args.push("-sDEVICE=jpeg".into());
                args.push(format!("-r{dpi}"));
                if ctx.from == "pdf" {
                    args.push("-dFirstPage=1".into());
                    args.push("-dLastPage=1".into());
                }
            }
            "tiff" => {
                args.push("-sDEVICE=tiff24nc".into());
                args.push(format!("-r{dpi}"));
            }
            other => {
                return Err(ConversionError::Unsupported(format!(
                    "ghostscript cannot write '{other}'"
                )));
            }
        }

        args.push(format!("-sOutputFile={}", ctx.output.display()));
        args.push(ctx.input.to_string_lossy().into_owned());
        run_cmd(bin, &args)?;
        Ok(vec![ctx.output.clone()])
    }
}

// --- Tesseract OCR ---

const TESS_EDGES: &[ConversionEdge] = &[
    ConversionEdge::new("png", "txt", 40),
    ConversionEdge::new("jpg", "txt", 40),
    ConversionEdge::new("tiff", "txt", 40),
    ConversionEdge::new("bmp", "txt", 40),
    ConversionEdge::new("webp", "txt", 40),
    ConversionEdge::with_flags("png", "pdf", 25, EdgeFlags::OCR),
    ConversionEdge::with_flags("jpg", "pdf", 25, EdgeFlags::OCR),
    ConversionEdge::with_flags("tiff", "pdf", 25, EdgeFlags::OCR),
];

pub struct TesseractConverter {
    bin: Option<PathBuf>,
}

impl TesseractConverter {
    pub fn detect() -> Self {
        Self {
            bin: find_in_path("tesseract"),
        }
    }
}

impl Converter for TesseractConverter {
    fn id(&self) -> &'static str {
        "tesseract"
    }

    fn description(&self) -> &'static str {
        "External OCR engine for images -> TXT / searchable PDF (Tesseract)"
    }

    fn is_available(&self) -> bool {
        self.bin.is_some()
    }

    fn max_concurrency(&self) -> usize {
        2
    }

    fn edges(&self) -> &[ConversionEdge] {
        TESS_EDGES
    }

    fn convert(&self, ctx: &ConversionContext<'_>) -> Result<Vec<PathBuf>, ConversionError> {
        let bin = self
            .bin
            .as_ref()
            .ok_or_else(|| ConversionError::EngineUnavailable {
                engine: self.id().into(),
            })?;

        let tmp_dir = unique_temp_dir("tess")?;
        let base = tmp_dir.join("out");
        let mut args = vec![
            ctx.input.to_string_lossy().into_owned(),
            base.to_string_lossy().into_owned(),
        ];
        if ctx.to == "pdf" {
            args.push("pdf".into());
        }

        let res = run_cmd(bin, &args);
        if let Err(e) = res {
            let _ = fs::remove_dir_all(&tmp_dir);
            return Err(e);
        }

        let expected = base.with_extension(ctx.to);
        if expected.exists() {
            fs::copy(&expected, ctx.output)?;
            let _ = fs::remove_dir_all(&tmp_dir);
            return Ok(vec![ctx.output.clone()]);
        }
        let _ = fs::remove_dir_all(&tmp_dir);
        Err(ConversionError::Failed(
            "tesseract did not produce expected output".into(),
        ))
    }
}

// --- Pandoc ---

const PANDOC_FORMATS: &[&str] = &[
    "md", "html", "rst", "tex", "org", "adoc", "typ", "mediawiki", "dbk", "ipynb", "textile",
    "man", "opml", "docx", "odt", "rtf", "epub", "txt",
];

pub struct PandocConverter {
    bin: Option<PathBuf>,
    edges: Vec<ConversionEdge>,
}

impl PandocConverter {
    pub fn detect() -> Self {
        Self {
            bin: find_in_path("pandoc"),
            edges: pandoc_edges().to_vec(),
        }
    }
}

fn pandoc_edges() -> &'static [ConversionEdge] {
    static EDGES: OnceLock<Vec<ConversionEdge>> = OnceLock::new();
    EDGES.get_or_init(|| {
        let mut out = Vec::new();
        for &f in PANDOC_FORMATS {
            for &t in PANDOC_FORMATS {
                if f != t {
                    out.push(ConversionEdge::new(f, t, 17));
                }
            }
            if f != "pptx" {
                out.push(ConversionEdge::new(f, "pptx", 19));
            }
        }
        out
    })
}

impl Converter for PandocConverter {
    fn id(&self) -> &'static str {
        "pandoc"
    }

    fn description(&self) -> &'static str {
        "External markup and document converter (Pandoc)"
    }

    fn is_available(&self) -> bool {
        self.bin.is_some()
    }

    fn edges(&self) -> &[ConversionEdge] {
        &self.edges
    }

    fn convert(&self, ctx: &ConversionContext<'_>) -> Result<Vec<PathBuf>, ConversionError> {
        let bin = self
            .bin
            .as_ref()
            .ok_or_else(|| ConversionError::EngineUnavailable {
                engine: self.id().into(),
            })?;
        let args = vec![
            ctx.input.to_string_lossy().into_owned(),
            "-o".into(),
            ctx.output.to_string_lossy().into_owned(),
        ];
        run_cmd(bin, &args)?;
        Ok(vec![ctx.output.clone()])
    }
}

// --- Calibre ---

const CALIBRE_IN: &[&str] = &[
    "epub", "mobi", "azw3", "azw", "azw4", "prc", "fb2", "lit", "lrf", "chm", "pdb", "pml", "rb",
    "snb", "tcr", "oeb", "htmlz", "txtz", "cbz", "cbr", "cbc", "pdf", "txt", "html", "docx",
];
const CALIBRE_OUT: &[&str] = &[
    "epub", "mobi", "azw3", "fb2", "htmlz", "txtz", "pdf", "txt", "html", "docx",
];

pub struct CalibreConverter {
    bin: Option<PathBuf>,
    edges: Vec<ConversionEdge>,
}

impl CalibreConverter {
    pub fn detect() -> Self {
        Self {
            bin: find_in_path("ebook-convert"),
            edges: calibre_edges().to_vec(),
        }
    }
}

fn calibre_edges() -> &'static [ConversionEdge] {
    static EDGES: OnceLock<Vec<ConversionEdge>> = OnceLock::new();
    EDGES.get_or_init(|| {
        let mut out = Vec::new();
        for &f in CALIBRE_IN {
            for &t in CALIBRE_OUT {
                if f != t {
                    out.push(ConversionEdge::new(f, t, 21));
                }
            }
        }
        out
    })
}

impl Converter for CalibreConverter {
    fn id(&self) -> &'static str {
        "calibre"
    }

    fn description(&self) -> &'static str {
        "External e-book converter (Calibre ebook-convert)"
    }

    fn is_available(&self) -> bool {
        self.bin.is_some()
    }

    fn max_concurrency(&self) -> usize {
        1
    }

    fn edges(&self) -> &[ConversionEdge] {
        &self.edges
    }

    fn convert(&self, ctx: &ConversionContext<'_>) -> Result<Vec<PathBuf>, ConversionError> {
        let bin = self
            .bin
            .as_ref()
            .ok_or_else(|| ConversionError::EngineUnavailable {
                engine: self.id().into(),
            })?;
        let args = vec![
            ctx.input.to_string_lossy().into_owned(),
            ctx.output.to_string_lossy().into_owned(),
        ];
        run_cmd(bin, &args)?;
        Ok(vec![ctx.output.clone()])
    }
}

// --- rhwp (HWP/HWPX) ---

const RHWP_EDGES: &[ConversionEdge] = &[
    ConversionEdge::new("hwp", "hwpx", 14),
    ConversionEdge::new("hwpx", "hwp", 14),
    ConversionEdge::new("hwp", "pdf", 14),
    ConversionEdge::new("hwpx", "pdf", 14),
    ConversionEdge::new("hwp", "md", 16),
    ConversionEdge::new("hwpx", "md", 16),
    ConversionEdge::new("hwp", "html", 16),
    ConversionEdge::new("hwpx", "html", 16),
    ConversionEdge::new("hwp", "txt", 16),
    ConversionEdge::new("hwpx", "txt", 16),
];

pub struct RhwpConverter {
    bin: Option<PathBuf>,
}

impl RhwpConverter {
    pub fn detect() -> Self {
        Self {
            bin: find_in_path("rhwp"),
        }
    }
}

impl Converter for RhwpConverter {
    fn id(&self) -> &'static str {
        "rhwp"
    }

    fn description(&self) -> &'static str {
        "External HWP / HWPX converter (rhwp)"
    }

    fn is_available(&self) -> bool {
        self.bin.is_some()
    }

    fn edges(&self) -> &[ConversionEdge] {
        RHWP_EDGES
    }

    fn convert(&self, ctx: &ConversionContext<'_>) -> Result<Vec<PathBuf>, ConversionError> {
        let bin = self
            .bin
            .as_ref()
            .ok_or_else(|| ConversionError::EngineUnavailable {
                engine: self.id().into(),
            })?;
        let args = vec![
            "convert".into(),
            ctx.input.to_string_lossy().into_owned(),
            "-o".into(),
            ctx.output.to_string_lossy().into_owned(),
        ];
        run_cmd(bin, &args)?;
        Ok(vec![ctx.output.clone()])
    }
}

// --- WeasyPrint (HTML -> PDF) ---

const WEASY_EDGES: &[ConversionEdge] = &[ConversionEdge::new("html", "pdf", 15)];

pub struct WeasyPrintConverter {
    bin: Option<PathBuf>,
}

impl WeasyPrintConverter {
    pub fn detect() -> Self {
        Self {
            bin: find_in_path("weasyprint"),
        }
    }
}

impl Converter for WeasyPrintConverter {
    fn id(&self) -> &'static str {
        "weasyprint"
    }

    fn description(&self) -> &'static str {
        "External HTML/CSS to PDF renderer (WeasyPrint)"
    }

    fn is_available(&self) -> bool {
        self.bin.is_some()
    }

    fn edges(&self) -> &[ConversionEdge] {
        WEASY_EDGES
    }

    fn convert(&self, ctx: &ConversionContext<'_>) -> Result<Vec<PathBuf>, ConversionError> {
        let bin = self
            .bin
            .as_ref()
            .ok_or_else(|| ConversionError::EngineUnavailable {
                engine: self.id().into(),
            })?;
        let args = vec![
            ctx.input.to_string_lossy().into_owned(),
            ctx.output.to_string_lossy().into_owned(),
        ];
        run_cmd(bin, &args)?;
        Ok(vec![ctx.output.clone()])
    }
}

// --- ExifTool (metadata strip) ---

const EXIF_FORMATS: &[&str] = &["jpg", "png", "webp", "tiff", "heic", "avif", "pdf", "mp4", "mov"];

pub struct ExifToolConverter {
    bin: Option<PathBuf>,
    edges: Vec<ConversionEdge>,
}

impl ExifToolConverter {
    pub fn detect() -> Self {
        Self {
            bin: find_in_path("exiftool"),
            edges: EXIF_FORMATS
                .iter()
                .map(|&f| ConversionEdge::with_flags(f, f, 5, EdgeFlags::METADATA_ONLY))
                .collect(),
        }
    }
}

impl Converter for ExifToolConverter {
    fn id(&self) -> &'static str {
        "exiftool"
    }

    fn description(&self) -> &'static str {
        "External metadata stripper/editor (ExifTool)"
    }

    fn is_available(&self) -> bool {
        self.bin.is_some()
    }

    fn edges(&self) -> &[ConversionEdge] {
        &self.edges
    }

    fn convert(&self, ctx: &ConversionContext<'_>) -> Result<Vec<PathBuf>, ConversionError> {
        let bin = self
            .bin
            .as_ref()
            .ok_or_else(|| ConversionError::EngineUnavailable {
                engine: self.id().into(),
            })?;
        fs::copy(ctx.input, ctx.output)?;
        let args = vec![
            "-all=".into(),
            "-overwrite_original".into(),
            ctx.output.to_string_lossy().into_owned(),
        ];
        run_cmd(bin, &args)?;
        Ok(vec![ctx.output.clone()])
    }
}

// --- Whisper (optional speech -> SRT subtitles) ---

const WHISPER_EDGES: &[ConversionEdge] = &[
    ConversionEdge::new("mp4", "srt", 30),
    ConversionEdge::new("mkv", "srt", 30),
    ConversionEdge::new("mov", "srt", 30),
    ConversionEdge::new("webm", "srt", 30),
    ConversionEdge::new("mp3", "srt", 25),
    ConversionEdge::new("wav", "srt", 25),
    ConversionEdge::new("m4a", "srt", 25),
    ConversionEdge::new("flac", "srt", 25),
    ConversionEdge::new("ogg", "srt", 25),
];

pub struct WhisperConverter {
    bin: Option<PathBuf>,
    model: Option<PathBuf>,
}

impl WhisperConverter {
    pub fn detect() -> Self {
        let bin = find_in_path("whisper-cli").or_else(|| find_in_path("whisper-cpp"));
        let model = crate::installer::engines_root().and_then(|root| {
            let p = root.join("whisper-model").join("ggml-base.bin");
            p.is_file().then_some(p)
        });
        Self { bin, model }
    }
}

impl Converter for WhisperConverter {
    fn id(&self) -> &'static str {
        "whisper"
    }

    fn description(&self) -> &'static str {
        "External speech-to-subtitle transcriber (whisper.cpp)"
    }

    fn is_available(&self) -> bool {
        self.bin.is_some() && self.model.is_some()
    }

    fn max_concurrency(&self) -> usize {
        1
    }

    fn edges(&self) -> &[ConversionEdge] {
        WHISPER_EDGES
    }

    fn convert(&self, ctx: &ConversionContext<'_>) -> Result<Vec<PathBuf>, ConversionError> {
        let (Some(bin), Some(model)) = (&self.bin, &self.model) else {
            return Err(ConversionError::EngineUnavailable {
                engine: self.id().into(),
            });
        };
        let tmp_dir = unique_temp_dir("whisper")?;
        let wav = tmp_dir.join("audio.wav");
        let out_base = tmp_dir.join("out");
        let ffmpeg = find_in_path("ffmpeg").ok_or_else(|| ConversionError::EngineUnavailable {
            engine: "ffmpeg".into(),
        })?;
        let ff_res = run_cmd(
            &ffmpeg,
            &[
                "-y".into(),
                "-hide_banner".into(),
                "-loglevel".into(),
                "error".into(),
                "-i".into(),
                ctx.input.to_string_lossy().into_owned(),
                "-ar".into(),
                "16000".into(),
                "-ac".into(),
                "1".into(),
                wav.to_string_lossy().into_owned(),
            ],
        );
        if let Err(e) = ff_res {
            let _ = fs::remove_dir_all(&tmp_dir);
            return Err(e);
        }
        let w_res = run_cmd(
            bin,
            &[
                "-m".into(),
                model.to_string_lossy().into_owned(),
                "-f".into(),
                wav.to_string_lossy().into_owned(),
                "-osrt".into(),
                "-of".into(),
                out_base.to_string_lossy().into_owned(),
            ],
        );
        let srt = out_base.with_extension("srt");
        if w_res.is_ok() && srt.exists() {
            fs::copy(&srt, ctx.output)?;
            let _ = fs::remove_dir_all(&tmp_dir);
            return Ok(vec![ctx.output.clone()]);
        }
        let _ = fs::remove_dir_all(&tmp_dir);
        Err(ConversionError::Failed("whisper did not produce SRT output".into()))
    }
}
