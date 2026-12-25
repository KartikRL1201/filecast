use filecast_core::job::{ConversionOptions, JobRequest};
use filecast_core::presets::{FolderMode, OutputRule};
use filecast_engines::EngineRegistry;
use image::{ImageBuffer, Rgba};
use lopdf::{Dictionary, Document, Object, Stream, content::{Content, Operation}};
use std::fs;
use std::path::Path;

fn write_test_png(path: &Path) {
    let img = ImageBuffer::from_fn(32, 24, |x, y| {
        Rgba([(x * 8) as u8, (y * 10) as u8, 180, 255])
    });
    img.save(path).unwrap();
}

fn write_test_pdf(path: &Path, label: &str) {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let font_id = doc.add_object(Dictionary::from_iter([
        ("Type", "Font".into()),
        ("Subtype", "Type1".into()),
        ("BaseFont", "Helvetica".into()),
    ]));
    let resources_id = doc.add_object(Dictionary::from_iter([(
        "Font",
        Dictionary::from_iter([("F1", font_id.into())]).into(),
    )]));
    let content = Content {
        operations: vec![
            Operation::new("BT", vec![]),
            Operation::new("Tf", vec!["F1".into(), 18.into()]),
            Operation::new("Td", vec![50.into(), 700.into()]),
            Operation::new("Tj", vec![Object::string_literal(label)]),
            Operation::new("ET", vec![]),
        ],
    };
    let content_id = doc.add_object(Stream::new(Dictionary::new(), content.encode().unwrap()));
    let page_id = doc.add_object(Dictionary::from_iter([
        ("Type", "Page".into()),
        ("Parent", pages_id.into()),
        ("MediaBox", vec![0.into(), 0.into(), 612.into(), 792.into()].into()),
        ("Contents", content_id.into()),
        ("Resources", resources_id.into()),
    ]));
    let pages = Dictionary::from_iter([
        ("Type", "Pages".into()),
        ("Kids", vec![page_id.into()].into()),
        ("Count", 1.into()),
    ]);
    doc.objects.insert(pages_id, Object::Dictionary(pages));
    let catalog_id = doc.add_object(Dictionary::from_iter([
        ("Type", "Catalog".into()),
        ("Pages", pages_id.into()),
    ]));
    doc.trailer.set("Root", catalog_id);
    doc.compress();
    doc.save(path).unwrap();
}

#[test]
fn raster_image_conversions_and_transforms() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("sample.png");
    write_test_png(&src);

    let registry = EngineRegistry::with_defaults();
    for target in ["jpg", "webp", "bmp", "qoi", "ico", "tiff"] {
        let req = JobRequest {
            inputs: vec![src.clone()],
            target_format: target.into(),
            options: ConversionOptions {
                quality: Some(85),
                resize_width: Some(16),
                grayscale: target == "bmp",
                ..Default::default()
            },
            output: OutputRule::default(),
        };
        let res = registry.execute_job(&req, &[]);
        assert_eq!(res.outcomes.len(), 1);
        let outcome = &res.outcomes[0];
        assert!(outcome.error.is_none(), "{target} failed: {:?}", outcome.error);
        assert!(outcome.outputs[0].exists());
    }
}

#[test]
fn svg_multi_hop_converts_to_webp_via_png() {
    let dir = tempfile::tempdir().unwrap();
    let svg = dir.path().join("icon.svg");
    fs::write(
        &svg,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64"><circle cx="32" cy="32" r="24" fill="#6c63ff"/></svg>"##,
    )
    .unwrap();

    let registry = EngineRegistry::with_defaults();
    let req = JobRequest {
        inputs: vec![svg],
        target_format: "webp".into(),
        options: ConversionOptions::default(),
        output: OutputRule::default(),
    };
    let res = registry.execute_job(&req, &[]);
    let outcome = &res.outcomes[0];
    assert!(outcome.error.is_none(), "{:?}", outcome.error);
    assert_eq!(outcome.route.len(), 2);
    assert!(outcome.route[0].contains("svg-resvg"));
    assert!(outcome.route[1].contains("image-rs"));
    assert!(outcome.outputs[0].exists());
}

#[test]
fn archive_pack_and_extract_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.txt");
    let b = dir.path().join("b.txt");
    fs::write(&a, "hello").unwrap();
    fs::write(&b, "world").unwrap();

    let registry = EngineRegistry::with_defaults();
    for fmt in ["zip", "tar.gz", "tar.zst"] {
        let pack_req = JobRequest {
            inputs: vec![a.clone(), b.clone()],
            target_format: fmt.into(),
            options: ConversionOptions {
                combine: true,
                ..Default::default()
            },
            output: OutputRule {
                folder_mode: FolderMode::Subfolder,
                subfolder_name: format!("packed_{}", fmt.replace('.', "_")),
                ..Default::default()
            },
        };
        let pack_res = registry.execute_job(&pack_req, &[]);
        let pack_out = &pack_res.outcomes[0];
        assert!(pack_out.error.is_none(), "{fmt} pack failed: {:?}", pack_out.error);
        let arc_path = &pack_out.outputs[0];

        let extract_req = JobRequest {
            inputs: vec![arc_path.clone()],
            target_format: "folder".into(),
            options: ConversionOptions::default(),
            output: OutputRule::default(),
        };
        let ext_res = registry.execute_job(&extract_req, &[]);
        let ext_out = &ext_res.outcomes[0];
        assert!(ext_out.error.is_none(), "{fmt} extract failed: {:?}", ext_out.error);
        let folder = &ext_out.outputs[0];
        assert_eq!(fs::read_to_string(folder.join("a.txt")).unwrap(), "hello");
        assert_eq!(fs::read_to_string(folder.join("b.txt")).unwrap(), "world");
    }
}

#[test]
fn data_format_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    let json = dir.path().join("items.json");
    fs::write(
        &json,
        r#"[{"name":"alice","score":42},{"name":"bob","score":99}]"#,
    )
    .unwrap();

    let registry = EngineRegistry::with_defaults();
    for target in ["yaml", "toml", "csv", "xml"] {
        let req = JobRequest {
            inputs: vec![json.clone()],
            target_format: target.into(),
            options: ConversionOptions::default(),
            output: OutputRule::default(),
        };
        let res = registry.execute_job(&req, &[]);
        let outcome = &res.outcomes[0];
        assert!(outcome.error.is_none(), "{target} failed: {:?}", outcome.error);
        let body = fs::read_to_string(&outcome.outputs[0]).unwrap();
        assert!(body.contains("alice"), "{target} missing alice:\n{body}");
    }
}

#[test]
fn markdown_to_html_renders_headings_and_tables() {
    let dir = tempfile::tempdir().unwrap();
    let md = dir.path().join("note.md");
    fs::write(&md, "# FileCast\n\n| A | B |\n|---|---|\n| 1 | 2 |\n").unwrap();

    let registry = EngineRegistry::with_defaults();
    let req = JobRequest {
        inputs: vec![md],
        target_format: "html".into(),
        options: ConversionOptions::default(),
        output: OutputRule::default(),
    };
    let res = registry.execute_job(&req, &[]);
    let outcome = &res.outcomes[0];
    assert!(outcome.error.is_none(), "{:?}", outcome.error);
    let html = fs::read_to_string(&outcome.outputs[0]).unwrap();
    assert!(html.contains("<h1>FileCast</h1>"));
    assert!(html.contains("<table>"));
}

#[test]
fn pdf_merge_and_split_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let p1 = dir.path().join("one.pdf");
    let p2 = dir.path().join("two.pdf");
    write_test_pdf(&p1, "Page One");
    write_test_pdf(&p2, "Page Two");

    let registry = EngineRegistry::with_defaults();
    let merge_req = JobRequest {
        inputs: vec![p1, p2],
        target_format: "pdf".into(),
        options: ConversionOptions {
            combine: true,
            ..Default::default()
        },
        output: OutputRule::default(),
    };
    let merge_res = registry.execute_job(&merge_req, &[]);
    let merge_out = &merge_res.outcomes[0];
    assert!(merge_out.error.is_none(), "{:?}", merge_out.error);
    let merged_path = &merge_out.outputs[0];

    let merged_doc = Document::load(merged_path).unwrap();
    assert_eq!(merged_doc.get_pages().len(), 2);

    let split_req = JobRequest {
        inputs: vec![merged_path.clone()],
        target_format: "folder".into(),
        options: ConversionOptions::default(),
        output: OutputRule::default(),
    };
    let split_res = registry.execute_job(&split_req, &[]);
    let split_out = &split_res.outcomes[0];
    assert!(split_out.error.is_none(), "{:?}", split_out.error);
    assert_eq!(split_out.outputs.len(), 2);
    assert!(split_out.outputs.iter().all(|p| p.exists()));
}

#[test]
fn subtitle_srt_vtt_ass_lrc_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    let srt = dir.path().join("captions.srt");
    fs::write(
        &srt,
        "1\n00:00:01,250 --> 00:00:04,500\nHello FileCast!\n\n2\n00:00:05,000 --> 00:00:08,000\nSecond line\n",
    )
    .unwrap();

    let registry = EngineRegistry::with_defaults();
    for target in ["vtt", "ass", "lrc", "txt"] {
        let req = JobRequest {
            inputs: vec![srt.clone()],
            target_format: target.into(),
            options: ConversionOptions::default(),
            output: OutputRule::default(),
        };
        let res = registry.execute_job(&req, &[]);
        let outcome = &res.outcomes[0];
        assert!(outcome.error.is_none(), "{target} failed: {:?}", outcome.error);
        let body = fs::read_to_string(&outcome.outputs[0]).unwrap();
        assert!(body.contains("Hello FileCast!"), "{target} body:\n{body}");
    }

    let vtt = dir.path().join("captions.vtt");
    let back_req = JobRequest {
        inputs: vec![vtt],
        target_format: "srt".into(),
        options: ConversionOptions::default(),
        output: OutputRule {
            folder_mode: FolderMode::Subfolder,
            subfolder_name: "roundtrip".into(),
            ..Default::default()
        },
    };
    let back_res = registry.execute_job(&back_req, &[]);
    assert!(back_res.outcomes[0].error.is_none());
    let back_srt = fs::read_to_string(&back_res.outcomes[0].outputs[0]).unwrap();
    assert!(back_srt.contains("00:00:01,250 --> 00:00:04,500"));
}

#[test]
fn ghostscript_and_libreoffice_multi_hop_when_installed() {
    let registry = EngineRegistry::with_defaults();
    let dir = tempfile::tempdir().unwrap();

    if registry.by_id("ghostscript").is_some_and(|e| e.is_available()) {
        let pdf = dir.path().join("gs_test.pdf");
        write_test_pdf(&pdf, "Ghostscript Test");
        let req = JobRequest {
            inputs: vec![pdf],
            target_format: "png".into(),
            options: ConversionOptions {
                dpi: Some(72),
                ..Default::default()
            },
            output: OutputRule::default(),
        };
        let res = registry.execute_job(&req, &[]);
        let o = &res.outcomes[0];
        assert!(o.error.is_none(), "gs pdf->png failed: {:?}", o.error);
        assert!(o.outputs[0].exists());
    }

    if registry.by_id("libreoffice").is_some_and(|e| e.is_available())
        && registry.by_id("ghostscript").is_some_and(|e| e.is_available())
    {
        let rtf = dir.path().join("slide_note.rtf");
        fs::write(&rtf, r"{\rtf1\ansi Hello LibreOffice!}").unwrap();
        let req = JobRequest {
            inputs: vec![rtf],
            target_format: "png".into(),
            options: ConversionOptions::default(),
            output: OutputRule::default(),
        };
        let res = registry.execute_job(&req, &[]);
        let o = &res.outcomes[0];
        assert!(o.error.is_none(), "lo rtf->pdf->png failed: {:?}", o.error);
        assert!(o.outputs[0].exists());
    }
}

#[test]
fn geo_geojson_gpx_kml_csv_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    let geojson = dir.path().join("places.geojson");
    fs::write(
        &geojson,
        r#"{"type":"FeatureCollection","features":[{"type":"Feature","properties":{"name":"Summit"},"geometry":{"type":"Point","coordinates":[77.5946,12.9716,920]}}]}"#,
    )
    .unwrap();

    let registry = EngineRegistry::with_defaults();
    for target in ["gpx", "kml", "csv"] {
        let req = JobRequest {
            inputs: vec![geojson.clone()],
            target_format: target.into(),
            options: ConversionOptions::default(),
            output: OutputRule::default(),
        };
        let res = registry.execute_job(&req, &[]);
        let o = &res.outcomes[0];
        assert!(o.error.is_none(), "geojson->{target} failed: {:?}", o.error);
        let body = fs::read_to_string(&o.outputs[0]).unwrap();
        assert!(body.contains("Summit"), "{target}:\n{body}");
    }

    let gpx = dir.path().join("places.gpx");
    let back = registry.execute_job(
        &JobRequest {
            inputs: vec![gpx],
            target_format: "geojson".into(),
            options: ConversionOptions::default(),
            output: OutputRule {
                folder_mode: FolderMode::Subfolder,
                subfolder_name: "back".into(),
                ..Default::default()
            },
        },
        &[],
    );
    assert!(back.outcomes[0].error.is_none());
    assert!(fs::read_to_string(&back.outcomes[0].outputs[0]).unwrap().contains("12.9716"));
}

#[test]
fn model3d_obj_stl_ply_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    let obj = dir.path().join("tri.obj");
    fs::write(&obj, "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n").unwrap();

    let registry = EngineRegistry::with_defaults();
    let to_stl = registry.execute_job(
        &JobRequest {
            inputs: vec![obj.clone()],
            target_format: "stl".into(),
            options: ConversionOptions::default(),
            output: OutputRule::default(),
        },
        &[],
    );
    assert!(to_stl.outcomes[0].error.is_none());
    let stl_bytes = fs::read(&to_stl.outcomes[0].outputs[0]).unwrap();
    assert_eq!(stl_bytes.len(), 84 + 50); // 1 binary STL triangle

    let to_ply = registry.execute_job(
        &JobRequest {
            inputs: vec![to_stl.outcomes[0].outputs[0].clone()],
            target_format: "ply".into(),
            options: ConversionOptions::default(),
            output: OutputRule::default(),
        },
        &[],
    );
    assert!(to_ply.outcomes[0].error.is_none());
    assert!(fs::read_to_string(&to_ply.outcomes[0].outputs[0]).unwrap().contains("element face 1"));
}

#[test]
fn palette_multi_hop_renders_swatch_png() {
    let dir = tempfile::tempdir().unwrap();
    let gpl = dir.path().join("brand.gpl");
    fs::write(
        &gpl,
        "GIMP Palette\nName: FileCast\nColumns: 3\n#\n127 119 221 Violet\n 29 158 117 Teal\n 20  22  32 Ink\n",
    )
    .unwrap();

    let registry = EngineRegistry::with_defaults();
    let to_act = registry.execute_job(
        &JobRequest {
            inputs: vec![gpl.clone()],
            target_format: "act".into(),
            options: ConversionOptions::default(),
            output: OutputRule::default(),
        },
        &[],
    );
    assert!(to_act.outcomes[0].error.is_none());
    assert_eq!(fs::read(&to_act.outcomes[0].outputs[0]).unwrap().len(), 772);

    // Multi-hop: gpl -> svg (palettes-rs) -> png (svg-resvg)!
    let to_png = registry.execute_job(
        &JobRequest {
            inputs: vec![gpl],
            target_format: "png".into(),
            options: ConversionOptions::default(),
            output: OutputRule::default(),
        },
        &[],
    );
    let o = &to_png.outcomes[0];
    assert!(o.error.is_none(), "gpl->png failed: {:?}", o.error);
    assert!(o.route.iter().any(|s| s.contains("palettes-rs")));
    assert!(o.route.iter().any(|s| s.contains("svg-resvg")));
    assert!(o.outputs[0].exists());
}

#[test]
fn records_vcf_ics_eml_har_fasta_canvas_work() {
    let dir = tempfile::tempdir().unwrap();
    let registry = EngineRegistry::with_defaults();

    let vcf = dir.path().join("contacts.vcf");
    fs::write(
        &vcf,
        "BEGIN:VCARD\nVERSION:3.0\nFN:Ada Lovelace\nEMAIL:ada@example.org\nTEL:12345\nEND:VCARD\n",
    )
    .unwrap();
    let r = registry.execute_job(
        &JobRequest {
            inputs: vec![vcf],
            target_format: "csv".into(),
            options: ConversionOptions::default(),
            output: OutputRule::default(),
        },
        &[],
    );
    assert!(r.outcomes[0].error.is_none());
    assert!(fs::read_to_string(&r.outcomes[0].outputs[0]).unwrap().contains("Ada Lovelace"));

    let ics = dir.path().join("event.ics");
    fs::write(
        &ics,
        "BEGIN:VCALENDAR\nBEGIN:VEVENT\nSUMMARY:Launch\nDTSTART:20261221T100000Z\nEND:VEVENT\nEND:VCALENDAR\n",
    )
    .unwrap();
    let r = registry.execute_job(
        &JobRequest {
            inputs: vec![ics],
            target_format: "json".into(),
            options: ConversionOptions::default(),
            output: OutputRule::default(),
        },
        &[],
    );
    assert!(r.outcomes[0].error.is_none());
    assert!(fs::read_to_string(&r.outcomes[0].outputs[0]).unwrap().contains("Launch"));

    let eml = dir.path().join("mail.eml");
    fs::write(&eml, "From: a@b.com\nTo: c@d.com\nSubject: Hi\n\nHello body\n").unwrap();
    let r = registry.execute_job(
        &JobRequest {
            inputs: vec![eml],
            target_format: "html".into(),
            options: ConversionOptions::default(),
            output: OutputRule::default(),
        },
        &[],
    );
    assert!(r.outcomes[0].error.is_none());
    assert!(fs::read_to_string(&r.outcomes[0].outputs[0]).unwrap().contains("Hello body"));

    let fasta = dir.path().join("dna.fasta");
    fs::write(&fasta, ">seq1\nACGTACGT\n>seq2\nACGTGCGT\n").unwrap();
    let r = registry.execute_job(
        &JobRequest {
            inputs: vec![fasta],
            target_format: "nex".into(),
            options: ConversionOptions::default(),
            output: OutputRule::default(),
        },
        &[],
    );
    assert!(r.outcomes[0].error.is_none());
    assert!(fs::read_to_string(&r.outcomes[0].outputs[0]).unwrap().contains("#NEXUS"));

    let canvas = dir.path().join("board.canvas");
    fs::write(
        &canvas,
        r#"{"nodes":[{"id":"1","type":"text","x":0,"y":0,"width":220,"height":90,"text":"FileCast Rocks"}]}"#,
    )
    .unwrap();
    let r = registry.execute_job(
        &JobRequest {
            inputs: vec![canvas],
            target_format: "png".into(),
            options: ConversionOptions::default(),
            output: OutputRule::default(),
        },
        &[],
    );
    assert!(r.outcomes[0].error.is_none(), "{:?}", r.outcomes[0].error);
    assert!(r.outcomes[0].outputs[0].exists());
}

#[test]
fn containers_kra_and_kmz_multi_hop() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let registry = EngineRegistry::with_defaults();

    // Fake KMZ zip containing doc.kml -> multi-hop KMZ -> KML -> GeoJSON!
    let kmz = dir.path().join("map.kmz");
    {
        let f = fs::File::create(&kmz).unwrap();
        let mut z = zip::ZipWriter::new(f);
        z.start_file("doc.kml", zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(b"<kml><Document><Placemark><name>Base</name><Point><coordinates>77.5,12.9</coordinates></Point></Placemark></Document></kml>").unwrap();
        z.finish().unwrap();
    }
    let r = registry.execute_job(
        &JobRequest {
            inputs: vec![kmz],
            target_format: "geojson".into(),
            options: ConversionOptions::default(),
            output: OutputRule::default(),
        },
        &[],
    );
    let o = &r.outcomes[0];
    assert!(o.error.is_none(), "kmz->geojson failed: {:?}", o.error);
    assert!(fs::read_to_string(&o.outputs[0]).unwrap().contains("Base"));
}

#[test]
fn pdf_converts_directly_to_docx_txt_html_and_pptx() {
    let dir = tempfile::tempdir().unwrap();
    let pdf = dir.path().join("report.pdf");
    write_test_pdf(&pdf, "Hello Real PDF");

    let registry = EngineRegistry::with_defaults();
    if registry.by_id("poppler").is_some_and(|e| e.is_available()) {
        for fmt in ["txt", "html"] {
            let r = registry.execute_job(
                &JobRequest {
                    inputs: vec![pdf.clone()],
                    target_format: fmt.into(),
                    options: ConversionOptions::default(),
                    output: OutputRule::default(),
                },
                &[],
            );
            let o = &r.outcomes[0];
            assert!(o.error.is_none(), "pdf->{fmt} failed: {:?}", o.error);
            assert!(o.route[0].contains("poppler"), "expected poppler, got {:?}", o.route);
            assert!(fs::read_to_string(&o.outputs[0]).unwrap().contains("Hello Real PDF"));
        }
    }

    if registry.by_id("libreoffice").is_some_and(|e| e.is_available()) {
        for fmt in ["docx", "odt", "pptx"] {
            let r = registry.execute_job(
                &JobRequest {
                    inputs: vec![pdf.clone()],
                    target_format: fmt.into(),
                    options: ConversionOptions::default(),
                    output: OutputRule::default(),
                },
                &[],
            );
            let o = &r.outcomes[0];
            assert!(o.error.is_none(), "pdf->{fmt} failed: {:?}", o.error);
            assert_eq!(o.route.len(), 1, "expected direct 1-hop route, got {:?}", o.route);
            assert!(o.route[0].contains("libreoffice"), "expected libreoffice, got {:?}", o.route);
            assert!(o.outputs[0].exists());
        }
    }
}

#[test]
fn office_ooxml_xlsx_tsv_docx_pptx_and_html_tables() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let registry = EngineRegistry::with_defaults();

    // 1. CSV -> XLSX -> TSV -> JSON pure-Rust round trip
    let csv = dir.path().join("sales.csv");
    fs::write(&csv, "item,qty\nApple,12\nPear,7\n").unwrap();
    let xlsx_res = registry.execute_job(
        &JobRequest {
            inputs: vec![csv],
            target_format: "xlsx".into(),
            options: ConversionOptions::default(),
            output: OutputRule::default(),
        },
        &[],
    );
    assert!(xlsx_res.outcomes[0].error.is_none(), "{:?}", xlsx_res.outcomes[0].error);
    assert!(xlsx_res.outcomes[0].route[0].contains("office-rs"));
    let xlsx_path = xlsx_res.outcomes[0].outputs[0].clone();

    let tsv_res = registry.execute_job(
        &JobRequest {
            inputs: vec![xlsx_path.clone()],
            target_format: "tsv".into(),
            options: ConversionOptions::default(),
            output: OutputRule::default(),
        },
        &[],
    );
    assert!(tsv_res.outcomes[0].error.is_none(), "{:?}", tsv_res.outcomes[0].error);
    let tsv_body = fs::read_to_string(&tsv_res.outcomes[0].outputs[0]).unwrap();
    assert!(tsv_body.contains("Apple\t12"));

    let json_res = registry.execute_job(
        &JobRequest {
            inputs: vec![xlsx_path],
            target_format: "json".into(),
            options: ConversionOptions::default(),
            output: OutputRule::default(),
        },
        &[],
    );
    assert!(json_res.outcomes[0].error.is_none());
    assert!(fs::read_to_string(&json_res.outcomes[0].outputs[0]).unwrap().contains("Pear"));

    // 2. Minimal DOCX with Heading, paragraph, and table -> MD / HTML / XLSX
    let docx = dir.path().join("memo.docx");
    {
        let f = fs::File::create(&docx).unwrap();
        let mut z = zip::ZipWriter::new(f);
        z.start_file("word/document.xml", zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Report</w:t></w:r></w:p><w:p><w:r><w:t>Body text here.</w:t></w:r></w:p><w:tbl><w:tr><w:tc><w:p><w:r><w:t>Name</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>Score</w:t></w:r></w:p></w:tc></w:tr><w:tr><w:tc><w:p><w:r><w:t>Ada</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>99</w:t></w:r></w:p></w:tc></w:tr></w:tbl></w:body></w:document>"#).unwrap();
        z.finish().unwrap();
    }
    for (target, needle) in [("md", "# Report"), ("txt", "Body text here."), ("html", "<h1>Report</h1>")] {
        let r = registry.execute_job(
            &JobRequest {
                inputs: vec![docx.clone()],
                target_format: target.into(),
                options: ConversionOptions::default(),
                output: OutputRule::default(),
            },
            &[],
        );
        assert!(r.outcomes[0].error.is_none(), "docx->{target}: {:?}", r.outcomes[0].error);
        assert!(fs::read_to_string(&r.outcomes[0].outputs[0]).unwrap().contains(needle));
    }
    let docx_xlsx = registry.execute_job(
        &JobRequest {
            inputs: vec![docx],
            target_format: "xlsx".into(),
            options: ConversionOptions::default(),
            output: OutputRule::default(),
        },
        &[],
    );
    assert!(docx_xlsx.outcomes[0].error.is_none(), "{:?}", docx_xlsx.outcomes[0].error);
    assert!(docx_xlsx.outcomes[0].outputs[0].exists());

    // 3. Minimal PPTX (2 slides + note) -> MD
    let pptx = dir.path().join("talk.pptx");
    {
        let f = fs::File::create(&pptx).unwrap();
        let mut z = zip::ZipWriter::new(f);
        z.start_file("ppt/slides/slide1.xml", zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(br#"<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:spTree><p:sp><p:txBody><a:p><a:r><a:t>Intro Slide</a:t></a:r></a:p><a:p><a:r><a:t>Key point</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#).unwrap();
        z.start_file("ppt/slides/slide2.xml", zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(br#"<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:spTree><p:sp><p:txBody><a:p><a:r><a:t>Wrap Up</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#).unwrap();
        z.start_file("ppt/notesSlides/notesSlide1.xml", zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(br#"<p:notes xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:spTree><p:sp><p:txBody><a:p><a:r><a:t>Say hello slowly.</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:notes>"#).unwrap();
        z.finish().unwrap();
    }
    let pptx_md = registry.execute_job(
        &JobRequest {
            inputs: vec![pptx],
            target_format: "md".into(),
            options: ConversionOptions::default(),
            output: OutputRule::default(),
        },
        &[],
    );
    assert!(pptx_md.outcomes[0].error.is_none(), "{:?}", pptx_md.outcomes[0].error);
    let md_out = fs::read_to_string(&pptx_md.outcomes[0].outputs[0]).unwrap();
    assert!(md_out.contains("# Intro Slide"));
    assert!(md_out.contains("Say hello slowly."));
    assert!(md_out.contains("---"));
    assert!(md_out.contains("## Wrap Up"));

    // 4. HTML table -> XLSX
    let html = dir.path().join("tbl.html");
    fs::write(&html, "<html><body><table><tr><th>K</th><th>V</th></tr><tr><td>A</td><td>1</td></tr></table></body></html>").unwrap();
    let html_xlsx = registry.execute_job(
        &JobRequest {
            inputs: vec![html],
            target_format: "xlsx".into(),
            options: ConversionOptions::default(),
            output: OutputRule::default(),
        },
        &[],
    );
    assert!(html_xlsx.outcomes[0].error.is_none(), "{:?}", html_xlsx.outcomes[0].error);

    // 5. DirectOnly guard: images must NEVER route to xlsx through PDF/DOCX!
    let planner = registry.planner(&[]);
    assert!(
        planner
            .plan(
                "png",
                "xlsx",
                filecast_core::planner::PlanRequest {
                    source_is_image: true,
                    ..Default::default()
                }
            )
            .is_none()
    );
}

#[test]
fn pdf_to_svg_and_tables_when_poppler_installed() {
    let registry = EngineRegistry::with_defaults();
    if !registry.by_id("poppler").is_some_and(|e| e.is_available()) {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let pdf = dir.path().join("table.pdf");
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let font_id = doc.add_object(Dictionary::from_iter([
        ("Type", "Font".into()),
        ("Subtype", "Type1".into()),
        ("BaseFont", "Courier".into()),
    ]));
    let resources_id = doc.add_object(Dictionary::from_iter([(
        "Font",
        Dictionary::from_iter([("F1", font_id.into())]).into(),
    )]));
    let content = Content {
        operations: vec![
            Operation::new("BT", vec![]),
            Operation::new("Tf", vec!["F1".into(), 12.into()]),
            Operation::new("Td", vec![50.into(), 700.into()]),
            Operation::new("Tj", vec![Object::string_literal("Item      Price")]),
            Operation::new("Td", vec![0.into(), (-18).into()]),
            Operation::new("Tj", vec![Object::string_literal("Widget    42")]),
            Operation::new("ET", vec![]),
        ],
    };
    let content_id = doc.add_object(Stream::new(Dictionary::new(), content.encode().unwrap()));
    let page_id = doc.add_object(Dictionary::from_iter([
        ("Type", "Page".into()),
        ("Parent", pages_id.into()),
        ("MediaBox", vec![0.into(), 0.into(), 612.into(), 792.into()].into()),
        ("Contents", content_id.into()),
        ("Resources", resources_id.into()),
    ]));
    doc.objects.insert(
        pages_id,
        Object::Dictionary(Dictionary::from_iter([
            ("Type", "Pages".into()),
            ("Kids", vec![page_id.into()].into()),
            ("Count", 1.into()),
        ])),
    );
    let catalog_id = doc.add_object(Dictionary::from_iter([
        ("Type", "Catalog".into()),
        ("Pages", pages_id.into()),
    ]));
    doc.trailer.set("Root", catalog_id);
    doc.save(&pdf).unwrap();

    let svg_res = registry.execute_job(
        &JobRequest {
            inputs: vec![pdf.clone()],
            target_format: "svg".into(),
            options: ConversionOptions::default(),
            output: OutputRule::default(),
        },
        &[],
    );
    assert!(svg_res.outcomes[0].error.is_none(), "{:?}", svg_res.outcomes[0].error);
    assert!(fs::read_to_string(&svg_res.outcomes[0].outputs[0]).unwrap().contains("<svg"));

    let xlsx_res = registry.execute_job(
        &JobRequest {
            inputs: vec![pdf],
            target_format: "xlsx".into(),
            options: ConversionOptions::default(),
            output: OutputRule::default(),
        },
        &[],
    );
    assert!(xlsx_res.outcomes[0].error.is_none(), "{:?}", xlsx_res.outcomes[0].error);
    assert!(xlsx_res.outcomes[0].outputs[0].exists());
}

#[test]
fn cad_svg_dxf_round_trip_and_dxf_to_png() {
    let dir = tempfile::tempdir().unwrap();
    let registry = EngineRegistry::with_defaults();
    let svg = dir.path().join("part.svg");
    fs::write(
        &svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><rect x="10" y="10" width="80" height="80"/><circle cx="50" cy="50" r="20"/></svg>"#,
    )
    .unwrap();

    let dxf_res = registry.execute_job(
        &JobRequest {
            inputs: vec![svg],
            target_format: "dxf".into(),
            options: ConversionOptions::default(),
            output: OutputRule::default(),
        },
        &[],
    );
    assert!(dxf_res.outcomes[0].error.is_none(), "{:?}", dxf_res.outcomes[0].error);
    let dxf_path = dxf_res.outcomes[0].outputs[0].clone();
    let dxf_body = fs::read_to_string(&dxf_path).unwrap();
    assert!(dxf_body.contains("CIRCLE"));

    // Multi-hop: DXF -> SVG (cad-rs) -> PNG (svg-resvg)!
    let png_res = registry.execute_job(
        &JobRequest {
            inputs: vec![dxf_path],
            target_format: "png".into(),
            options: ConversionOptions::default(),
            output: OutputRule::default(),
        },
        &[],
    );
    assert!(png_res.outcomes[0].error.is_none(), "{:?}", png_res.outcomes[0].error);
    assert!(png_res.outcomes[0].outputs[0].exists());
}

#[test]
fn model3d_glb_round_trip_and_shp_to_geojson() {
    let dir = tempfile::tempdir().unwrap();
    let registry = EngineRegistry::with_defaults();

    // OBJ -> GLB -> OBJ
    let obj = dir.path().join("mesh.obj");
    fs::write(&obj, "v 0 0 0\nv 2 0 0\nv 0 2 0\nf 1 2 3\n").unwrap();
    let glb_res = registry.execute_job(
        &JobRequest {
            inputs: vec![obj],
            target_format: "glb".into(),
            options: ConversionOptions::default(),
            output: OutputRule::default(),
        },
        &[],
    );
    assert!(glb_res.outcomes[0].error.is_none(), "{:?}", glb_res.outcomes[0].error);
    let glb_path = glb_res.outcomes[0].outputs[0].clone();
    assert_eq!(&fs::read(&glb_path).unwrap()[0..4], b"glTF");

    let back_obj = registry.execute_job(
        &JobRequest {
            inputs: vec![glb_path],
            target_format: "obj".into(),
            options: ConversionOptions::default(),
            output: OutputRule {
                folder_mode: FolderMode::Subfolder,
                subfolder_name: "back".into(),
                ..Default::default()
            },
        },
        &[],
    );
    assert!(back_obj.outcomes[0].error.is_none(), "{:?}", back_obj.outcomes[0].error);
    assert!(fs::read_to_string(&back_obj.outcomes[0].outputs[0]).unwrap().contains("f 1 2 3"));

    // Minimal valid ESRI Shapefile (.shp) with 1 Point record -> GeoJSON
    let shp = dir.path().join("pt.shp");
    let mut bytes = vec![0u8; 100];
    bytes[0..4].copy_from_slice(&9994i32.to_be_bytes());
    bytes[24..28].copy_from_slice(&((100 + 8 + 20) as i32 / 2).to_be_bytes());
    bytes[28..32].copy_from_slice(&1000i32.to_le_bytes());
    bytes[32..36].copy_from_slice(&1i32.to_le_bytes()); // Point
    bytes.extend_from_slice(&1i32.to_be_bytes()); // record 1
    bytes.extend_from_slice(&10i32.to_be_bytes()); // 10 words = 20 bytes
    bytes.extend_from_slice(&1i32.to_le_bytes()); // Point shape
    bytes.extend_from_slice(&77.59f64.to_le_bytes()); // lon
    bytes.extend_from_slice(&12.97f64.to_le_bytes()); // lat
    fs::write(&shp, bytes).unwrap();

    let gj_res = registry.execute_job(
        &JobRequest {
            inputs: vec![shp],
            target_format: "geojson".into(),
            options: ConversionOptions::default(),
            output: OutputRule::default(),
        },
        &[],
    );
    assert!(gj_res.outcomes[0].error.is_none(), "{:?}", gj_res.outcomes[0].error);
    assert!(fs::read_to_string(&gj_res.outcomes[0].outputs[0]).unwrap().contains("77.59"));
}

#[test]
fn midi_to_musicxml_and_font_ttf_woff_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let registry = EngineRegistry::with_defaults();

    // Minimal Standard MIDI file: 1 note (Middle C = 60)
    let mid = dir.path().join("song.mid");
    let track: Vec<u8> = vec![
        0x00, 0x90, 60, 100, // delta 0, Note On C4
        0x83, 0x60, 0x80, 60, 0, // delta 480, Note Off C4
        0x00, 0xFF, 0x2F, 0x00, // End of track
    ];
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"MThd");
    bytes.extend_from_slice(&6u32.to_be_bytes());
    bytes.extend_from_slice(&0u16.to_be_bytes()); // format 0
    bytes.extend_from_slice(&1u16.to_be_bytes()); // 1 track
    bytes.extend_from_slice(&480u16.to_be_bytes()); // ticks/quarter
    bytes.extend_from_slice(b"MTrk");
    bytes.extend_from_slice(&(track.len() as u32).to_be_bytes());
    bytes.extend_from_slice(&track);
    fs::write(&mid, bytes).unwrap();

    let xml_res = registry.execute_job(
        &JobRequest {
            inputs: vec![mid],
            target_format: "musicxml".into(),
            options: ConversionOptions::default(),
            output: OutputRule::default(),
        },
        &[],
    );
    assert!(xml_res.outcomes[0].error.is_none(), "{:?}", xml_res.outcomes[0].error);
    let xml = fs::read_to_string(&xml_res.outcomes[0].outputs[0]).unwrap();
    assert!(xml.contains("<step>C</step>"));
    assert!(xml.contains("<octave>4</octave>"));

    // Font round-trip using a real system TTF if present!
    let sys_ttf = std::path::Path::new("/usr/share/fonts/liberation/LiberationSans-Bold.ttf");
    if sys_ttf.exists() {
        let woff_res = registry.execute_job(
            &JobRequest {
                inputs: vec![sys_ttf.to_path_buf()],
                target_format: "woff".into(),
                options: ConversionOptions::default(),
                output: OutputRule {
                    folder_mode: FolderMode::Fixed,
                    fixed_dir: Some(dir.path().to_path_buf()),
                    ..Default::default()
                },
            },
            &[],
        );
        assert!(woff_res.outcomes[0].error.is_none(), "{:?}", woff_res.outcomes[0].error);
        let woff_path = woff_res.outcomes[0].outputs[0].clone();
        assert_eq!(&fs::read(&woff_path).unwrap()[0..4], b"wOFF");

        let back_ttf = registry.execute_job(
            &JobRequest {
                inputs: vec![woff_path],
                target_format: "ttf".into(),
                options: ConversionOptions::default(),
                output: OutputRule {
                    folder_mode: FolderMode::Subfolder,
                    subfolder_name: "fontback".into(),
                    ..Default::default()
                },
            },
            &[],
        );
        assert!(back_ttf.outcomes[0].error.is_none(), "{:?}", back_ttf.outcomes[0].error);
        assert!(fs::read(&back_ttf.outcomes[0].outputs[0]).unwrap().len() > 1000);
    }
}

#[test]
fn font_woff2_round_trip_and_fbx_ascii_convert() {
    let dir = tempfile::tempdir().unwrap();
    let registry = EngineRegistry::with_defaults();

    // WOFF2 round-trip using a real system TTF if present.
    let sys_ttf = std::path::Path::new("/usr/share/fonts/liberation/LiberationSans-Bold.ttf");
    if sys_ttf.exists() {
        let woff2_res = registry.execute_job(
            &JobRequest {
                inputs: vec![sys_ttf.to_path_buf()],
                target_format: "woff2".into(),
                options: ConversionOptions::default(),
                output: OutputRule {
                    folder_mode: FolderMode::Fixed,
                    fixed_dir: Some(dir.path().to_path_buf()),
                    ..Default::default()
                },
            },
            &[],
        );
        assert!(
            woff2_res.outcomes[0].error.is_none(),
            "{:?}",
            woff2_res.outcomes[0].error
        );
        let woff2_path = woff2_res.outcomes[0].outputs[0].clone();
        let woff2_bytes = fs::read(&woff2_path).unwrap();
        assert_eq!(&woff2_bytes[0..4], b"wOF2");
        assert!(woff2_bytes.len() < fs::read(sys_ttf).unwrap().len());

        let back_ttf = registry.execute_job(
            &JobRequest {
                inputs: vec![woff2_path],
                target_format: "ttf".into(),
                options: ConversionOptions::default(),
                output: OutputRule {
                    folder_mode: FolderMode::Subfolder,
                    subfolder_name: "woff2back".into(),
                    ..Default::default()
                },
            },
            &[],
        );
        assert!(
            back_ttf.outcomes[0].error.is_none(),
            "{:?}",
            back_ttf.outcomes[0].error
        );
        let restored = fs::read(&back_ttf.outcomes[0].outputs[0]).unwrap();
        assert_eq!(&restored[0..4], &[0x00, 0x01, 0x00, 0x00]);
    }

    // ASCII FBX 7.x triangle -> GLB and OBJ
    let fbx = dir.path().join("tri.fbx");
    fs::write(
        &fbx,
        r#"; FBX 7.4.0 project file
Objects:  {
    Geometry: 1001, "Geometry::Tri", "Mesh" {
        Vertices: *9 {
            a: 0,0,0,1,0,0,0,1,0
        }
        PolygonVertexIndex: *3 {
            a: 0,1,-3
        }
    }
}
"#,
    )
    .unwrap();

    let glb_res = registry.execute_job(
        &JobRequest {
            inputs: vec![fbx.clone()],
            target_format: "glb".into(),
            options: ConversionOptions::default(),
            output: OutputRule::default(),
        },
        &[],
    );
    assert!(glb_res.outcomes[0].error.is_none(), "{:?}", glb_res.outcomes[0].error);
    let glb_bytes = fs::read(&glb_res.outcomes[0].outputs[0]).unwrap();
    assert_eq!(&glb_bytes[0..4], b"glTF");

    let obj_res = registry.execute_job(
        &JobRequest {
            inputs: vec![fbx],
            target_format: "obj".into(),
            options: ConversionOptions::default(),
            output: OutputRule::default(),
        },
        &[],
    );
    assert!(obj_res.outcomes[0].error.is_none(), "{:?}", obj_res.outcomes[0].error);
    let obj_text = fs::read_to_string(&obj_res.outcomes[0].outputs[0]).unwrap();
    assert!(obj_text.contains("f 1 2 3"));
}

#[test]
fn gpkg_to_geojson_via_sqlite3() {
    let Some(sqlite3) = filecast_engines::find_in_path("sqlite3") else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let gpkg = dir.path().join("places.gpkg");

    // GeoPackage Binary Point(77.59, 12.97): "GP", ver=0, flags=0x01 (LE, no env), srs_id=4326,
    // followed by WKB Point LE (1, type=1, x=77.59, y=12.97).
    let mut gp = Vec::new();
    gp.extend_from_slice(b"GP");
    gp.push(0u8);
    gp.push(1u8);
    gp.extend_from_slice(&4326u32.to_le_bytes());
    gp.push(1u8);
    gp.extend_from_slice(&1u32.to_le_bytes());
    gp.extend_from_slice(&77.59f64.to_le_bytes());
    gp.extend_from_slice(&12.97f64.to_le_bytes());
    let hex: String = gp.iter().map(|b| format!("{b:02X}")).collect();

    let sql = format!(
        "CREATE TABLE gpkg_geometry_columns (table_name TEXT, column_name TEXT, geometry_type_name TEXT, srs_id INTEGER, z INTEGER, m INTEGER); \
         INSERT INTO gpkg_geometry_columns VALUES ('places', 'geom', 'POINT', 4326, 0, 0); \
         CREATE TABLE places (fid INTEGER PRIMARY KEY, geom BLOB); \
         INSERT INTO places VALUES (1, X'{hex}');"
    );
    let status = std::process::Command::new(sqlite3)
        .arg(&gpkg)
        .arg(&sql)
        .status()
        .unwrap();
    assert!(status.success());

    let registry = EngineRegistry::with_defaults();
    let res = registry.execute_job(
        &JobRequest {
            inputs: vec![gpkg],
            target_format: "geojson".into(),
            options: ConversionOptions::default(),
            output: OutputRule::default(),
        },
        &[],
    );
    assert!(res.outcomes[0].error.is_none(), "{:?}", res.outcomes[0].error);
    let json = fs::read_to_string(&res.outcomes[0].outputs[0]).unwrap();
    assert!(json.contains("77.59"));
    assert!(json.contains("12.97"));
}

#[test]
fn outlook_msg_to_eml_and_chained_txt() {
    let dir = tempfile::tempdir().unwrap();
    let msg = dir.path().join("hello.msg");

    // Build a minimal valid CFBF v3 file (512-byte sectors) using mini-FAT for Subject + Body.
    let utf16_bytes = |s: &str| -> Vec<u8> {
        s.encode_utf16()
            .chain(std::iter::once(0))
            .flat_map(|u| u.to_le_bytes())
            .collect()
    };
    let subject = utf16_bytes("Test Subject");
    let body = utf16_bytes("Hello from FileCast MSG parser!");

    // Helper to build a 128-byte CFBF directory entry.
    let make_dir = |name: &str, obj_type: u8, start: u32, size: u32| -> [u8; 128] {
        let mut e = [0u8; 128];
        if !name.is_empty() {
            let nb = utf16_bytes(name);
            let len = nb.len().min(64);
            e[..len].copy_from_slice(&nb[..len]);
            e[0x40..0x42].copy_from_slice(&(len as u16).to_le_bytes());
        }
        e[0x42] = obj_type;
        e[0x74..0x78].copy_from_slice(&start.to_le_bytes());
        e[0x78..0x7C].copy_from_slice(&size.to_le_bytes());
        e
    };

    // Mini-stream layout (64-byte mini-sectors):
    //   mini-sector 0: subject (<= 64 bytes)
    //   mini-sector 1: body (<= 64 bytes)
    //   Wait: "Hello from FileCast MSG parser!\0" is 32 UTF-16 units = 64 bytes.
    let mut mini_stream = [0u8; 512];
    mini_stream[..subject.len()].copy_from_slice(&subject);
    mini_stream[64..64 + body.len()].copy_from_slice(&body);

    // Header (512 bytes)
    let mut hdr = [0xFFu8; 512];
    hdr[..8].copy_from_slice(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]);
    hdr[0x08..0x18].fill(0); // CLSID
    hdr[0x18..0x1A].copy_from_slice(&0x003Eu16.to_le_bytes()); // minor ver
    hdr[0x1A..0x1C].copy_from_slice(&3u16.to_le_bytes()); // major ver 3
    hdr[0x1C..0x1E].copy_from_slice(&0xFFFEu16.to_le_bytes()); // byte order
    hdr[0x1E..0x20].copy_from_slice(&9u16.to_le_bytes()); // sector shift (512)
    hdr[0x20..0x22].copy_from_slice(&6u16.to_le_bytes()); // mini shift (64)
    hdr[0x22..0x2C].fill(0); // reserved + num dir sectors (0 for v3)
    hdr[0x2C..0x30].copy_from_slice(&1u32.to_le_bytes()); // num FAT sectors
    hdr[0x30..0x34].copy_from_slice(&1u32.to_le_bytes()); // first dir sector = 1
    hdr[0x34..0x38].fill(0); // tx sig
    hdr[0x38..0x3C].copy_from_slice(&4096u32.to_le_bytes()); // mini cutoff
    hdr[0x3C..0x40].copy_from_slice(&3u32.to_le_bytes()); // first mini-FAT sector = 3
    hdr[0x40..0x44].copy_from_slice(&1u32.to_le_bytes()); // num mini-FAT sectors = 1
    hdr[0x44..0x48].copy_from_slice(&0xFFFFFFFEu32.to_le_bytes()); // first DIFAT = ENDOFCHAIN
    hdr[0x48..0x4C].copy_from_slice(&0u32.to_le_bytes()); // num DIFAT sectors = 0
    hdr[0x4C..0x50].copy_from_slice(&0u32.to_le_bytes()); // DIFAT[0] = sector 0 (FAT)

    // Sector 0: FAT
    let mut fat = [0xFFu8; 512];
    let set_u32 = |buf: &mut [u8], idx: usize, val: u32| {
        buf[idx * 4..idx * 4 + 4].copy_from_slice(&val.to_le_bytes());
    };
    set_u32(&mut fat, 0, 0xFFFFFFFD); // FAT sector
    set_u32(&mut fat, 1, 0xFFFFFFFE); // Dir sector
    set_u32(&mut fat, 2, 0xFFFFFFFE); // Mini-stream sector
    set_u32(&mut fat, 3, 0xFFFFFFFE); // Mini-FAT sector

    // Sector 1: Directory (4 x 128 bytes)
    let mut dir_sec = [0u8; 512];
    dir_sec[0..128].copy_from_slice(&make_dir("Root Entry", 5, 2, 128));
    dir_sec[128..256].copy_from_slice(&make_dir("__substg1.0_0037001F", 2, 0, subject.len() as u32));
    dir_sec[256..384].copy_from_slice(&make_dir("__substg1.0_1000001F", 2, 1, body.len() as u32));
    dir_sec[384..512].copy_from_slice(&make_dir("", 0, 0xFFFFFFFF, 0));

    // Sector 3: Mini-FAT
    let mut mini_fat = [0xFFu8; 512];
    set_u32(&mut mini_fat, 0, 0xFFFFFFFE); // subject ends in 1 mini-sector
    set_u32(&mut mini_fat, 1, 0xFFFFFFFE); // body ends in 1 mini-sector

    let mut file_bytes = Vec::with_capacity(512 * 5);
    file_bytes.extend_from_slice(&hdr);
    file_bytes.extend_from_slice(&fat);
    file_bytes.extend_from_slice(&dir_sec);
    file_bytes.extend_from_slice(&mini_stream);
    file_bytes.extend_from_slice(&mini_fat);
    fs::write(&msg, file_bytes).unwrap();

    let registry = EngineRegistry::with_defaults();
    let eml_res = registry.execute_job(
        &JobRequest {
            inputs: vec![msg.clone()],
            target_format: "eml".into(),
            options: ConversionOptions::default(),
            output: OutputRule::default(),
        },
        &[],
    );
    assert!(eml_res.outcomes[0].error.is_none(), "{:?}", eml_res.outcomes[0].error);
    let eml = fs::read_to_string(&eml_res.outcomes[0].outputs[0]).unwrap();
    assert!(eml.contains("Subject: Test Subject"));
    assert!(eml.contains("Hello from FileCast MSG parser!"));

    // Verify auto-chaining MSG -> EML -> TXT via records-rs!
    let txt_res = registry.execute_job(
        &JobRequest {
            inputs: vec![msg],
            target_format: "txt".into(),
            options: ConversionOptions::default(),
            output: OutputRule::default(),
        },
        &[],
    );
    assert!(txt_res.outcomes[0].error.is_none(), "{:?}", txt_res.outcomes[0].error);
    assert_eq!(txt_res.outcomes[0].route.len(), 2);
}
