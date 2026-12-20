use filecast_core::job::{ConversionContext, ConversionError, Converter};
use filecast_core::planner::ConversionEdge;
use lopdf::{Document, Object, ObjectId};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

const EDGES: &[ConversionEdge] = &[
    ConversionEdge::new("pdf", "folder", 10),
    ConversionEdge::new("pdf", "pdf", 10),
];

pub struct PdfLopdfConverter;

impl PdfLopdfConverter {
    pub fn new() -> Self {
        Self
    }
}

impl Default for PdfLopdfConverter {
    fn default() -> Self {
        Self::new()
    }
}

/// Merges multiple PDF files into a single output PDF while preserving object references.
pub fn merge_pdfs(inputs: &[PathBuf], output: &Path) -> Result<(), ConversionError> {
    if inputs.is_empty() {
        return Err(ConversionError::Failed("no PDF files provided".into()));
    }

    let mut max_id = 1u32;
    let mut documents_pages: BTreeMap<ObjectId, Object> = BTreeMap::new();
    let mut documents_objects: BTreeMap<ObjectId, Object> = BTreeMap::new();

    for path in inputs {
        let mut doc = Document::load(path)
            .map_err(|e| ConversionError::Failed(format!("failed to load {}: {e}", path.display())))?;
        doc.renumber_objects_with(max_id);
        max_id = doc.max_id + 1;

        for (_, object_id) in doc.get_pages() {
            let obj = doc
                .get_object(object_id)
                .map_err(|e| ConversionError::Failed(e.to_string()))?
                .clone();
            documents_pages.insert(object_id, obj);
        }
        documents_objects.extend(doc.objects);
    }

    let mut merged = Document::with_version("1.5");
    let mut catalog_object: Option<(ObjectId, Object)> = None;
    let mut pages_object: Option<(ObjectId, Object)> = None;

    for (object_id, object) in documents_objects {
        match object.type_name().unwrap_or(b"") {
            b"Catalog" => {
                catalog_object = Some((catalog_object.map(|(id, _)| id).unwrap_or(object_id), object));
            }
            b"Pages" => {
                if let Ok(dict) = object.as_dict() {
                    let mut dict = dict.clone();
                    if let Some((_, ref prev)) = pages_object
                        && let Ok(prev_dict) = prev.as_dict()
                    {
                        dict.extend(prev_dict);
                    }
                    pages_object = Some((
                        pages_object.map(|(id, _)| id).unwrap_or(object_id),
                        Object::Dictionary(dict),
                    ));
                }
            }
            b"Page" | b"Outlines" | b"Outline" => {}
            _ => {
                merged.objects.insert(object_id, object);
            }
        }
    }

    let (pages_id, pages_obj) = pages_object
        .ok_or_else(|| ConversionError::Failed("source PDFs missing Pages root".into()))?;
    let (catalog_id, catalog_obj) = catalog_object
        .ok_or_else(|| ConversionError::Failed("source PDFs missing Catalog".into()))?;

    for (page_id, mut page_obj) in documents_pages {
        if let Ok(dict) = page_obj.as_dict_mut() {
            dict.set("Parent", pages_id);
        }
        merged.objects.insert(page_id, page_obj);
    }

    if let Object::Dictionary(mut dict) = pages_obj {
        let kids: Vec<Object> = merged
            .objects
            .iter()
            .filter(|(_, o)| o.type_name().ok() == Some(b"Page"))
            .map(|(id, _)| Object::Reference(*id))
            .collect();
        dict.set("Count", kids.len() as u32);
        dict.set("Kids", kids);
        merged.objects.insert(pages_id, Object::Dictionary(dict));
    }

    if let Object::Dictionary(mut dict) = catalog_obj {
        dict.set("Pages", pages_id);
        dict.remove(b"Outlines");
        merged.objects.insert(catalog_id, Object::Dictionary(dict));
    }

    merged.trailer.set("Root", catalog_id);
    merged.max_id = merged.objects.keys().map(|(id, _)| *id).max().unwrap_or(1);
    merged.renumber_objects();
    merged.adjust_zero_pages();
    merged
        .save(output)
        .map_err(|e| ConversionError::Failed(format!("failed to save merged PDF: {e}")))?;
    Ok(())
}

/// Splits a PDF into one single-page PDF file per page inside `dest_dir`.
pub fn split_pdf(input: &Path, dest_dir: &Path) -> Result<Vec<PathBuf>, ConversionError> {
    let doc = Document::load(input)
        .map_err(|e| ConversionError::Failed(format!("failed to load PDF: {e}")))?;
    let pages = doc.get_pages();
    if pages.is_empty() {
        return Err(ConversionError::Failed("PDF contains no pages".into()));
    }

    fs::create_dir_all(dest_dir)?;
    let stem = input
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("page");

    let mut outputs = Vec::with_capacity(pages.len());
    for page_num in pages.keys() {
        let mut single = doc.clone();
        let to_delete: Vec<u32> = single
            .get_pages()
            .keys()
            .copied()
            .filter(|p| p != page_num)
            .collect();
        single.delete_pages(&to_delete);
        single.prune_objects();
        single.renumber_objects();

        let out = dest_dir.join(format!("{stem}_page_{page_num:03}.pdf"));
        single
            .save(&out)
            .map_err(|e| ConversionError::Failed(format!("failed to save page {page_num}: {e}")))?;
        outputs.push(out);
    }

    Ok(outputs)
}

impl Converter for PdfLopdfConverter {
    fn id(&self) -> &'static str {
        "pdf-lopdf"
    }

    fn description(&self) -> &'static str {
        "Built-in pure-Rust PDF merge and split engine (lopdf)"
    }

    fn is_available(&self) -> bool {
        true
    }

    fn edges(&self) -> &[ConversionEdge] {
        EDGES
    }

    fn convert(&self, ctx: &ConversionContext<'_>) -> Result<Vec<PathBuf>, ConversionError> {
        match (ctx.from, ctx.to) {
            ("pdf", "folder") => split_pdf(ctx.input, ctx.output),
            ("pdf", "pdf") => {
                if ctx.inputs.len() > 1 {
                    merge_pdfs(ctx.inputs, ctx.output)?;
                } else {
                    let mut doc = Document::load(ctx.input)
                        .map_err(|e| ConversionError::Failed(format!("invalid PDF: {e}")))?;
                    doc.compress();
                    doc.save(ctx.output)
                        .map_err(|e| ConversionError::Failed(format!("PDF save failed: {e}")))?;
                }
                Ok(vec![ctx.output.clone()])
            }
            _ => Err(ConversionError::Unsupported(format!(
                "pdf-lopdf cannot convert '{}' to '{}'",
                ctx.from, ctx.to
            ))),
        }
    }
}
