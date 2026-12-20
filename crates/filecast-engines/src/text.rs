use filecast_core::job::{ConversionContext, ConversionError, Converter};
use filecast_core::planner::ConversionEdge;
use pulldown_cmark::{Options, Parser, html};
use std::fs;
use std::path::PathBuf;

const EDGES: &[ConversionEdge] = &[
    ConversionEdge::new("md", "html", 10),
    ConversionEdge::new("txt", "html", 10),
];

pub struct TextConverter;

impl TextConverter {
    pub fn new() -> Self {
        Self
    }
}

impl Default for TextConverter {
    fn default() -> Self {
        Self::new()
    }
}

fn escape_html(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn wrap_html(title: &str, body: &str) -> String {
    format!(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\n<title>{}</title>\n<style>body{{font-family:system-ui,sans-serif;max-width:72ch;margin:2rem auto;padding:0 1rem;line-height:1.6}}pre,code{{background:#f4f4f6;border-radius:4px}}pre{{padding:.8rem;overflow:auto}}</style>\n</head>\n<body>\n{body}\n</body>\n</html>\n",
        escape_html(title)
    )
}

impl Converter for TextConverter {
    fn id(&self) -> &'static str {
        "text-rs"
    }

    fn description(&self) -> &'static str {
        "Built-in pure-Rust Markdown/Text to HTML converter (pulldown-cmark)"
    }

    fn is_available(&self) -> bool {
        true
    }

    fn edges(&self) -> &[ConversionEdge] {
        EDGES
    }

    fn convert(&self, ctx: &ConversionContext<'_>) -> Result<Vec<PathBuf>, ConversionError> {
        let content = fs::read_to_string(ctx.input)?;
        let title = ctx
            .input
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Document");

        let body = match ctx.from {
            "md" => {
                let mut opts = Options::empty();
                opts.insert(Options::ENABLE_TABLES);
                opts.insert(Options::ENABLE_STRIKETHROUGH);
                opts.insert(Options::ENABLE_TASKLISTS);
                let parser = Parser::new_ext(&content, opts);
                let mut html_out = String::new();
                html::push_html(&mut html_out, parser);
                html_out
            }
            "txt" => format!("<pre>{}</pre>", escape_html(&content)),
            _ => {
                return Err(ConversionError::Unsupported(format!(
                    "text-rs cannot convert '{}' to '{}'",
                    ctx.from, ctx.to
                )));
            }
        };

        fs::write(ctx.output, wrap_html(title, &body))?;
        Ok(vec![ctx.output.clone()])
    }
}
