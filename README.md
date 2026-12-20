# FileCast

**Drag. Drop. Converted — in under 10 MB of RAM.**

FileCast is a native Rust rewrite of the core idea behind [Filee](https://github.com/KnifeLemon/Filee): a fast, offline, Linux-first file converter with a radial **donut menu** that opens right at your cursor.

> **Status:** Design & architecture phase. No application code has been written yet. See [ARCHITECTURE.md](ARCHITECTURE.md) for the technical blueprint.

---

## Why FileCast?

Filee is a great concept, but its .NET + Avalonia + Skia stack sits at **>300 MB of memory at idle** just waiting in the background. FileCast keeps the same instant workflow while stripping away the heavy runtime:

- **< 10 MB idle RAM** — goal is **1.5–3 MB RSS** for the background daemon (`filecastd`).
- **Instant donut menu** — CPU-rendered radial ring opens in milliseconds with zero GPU driver bloat.
- **No permanent memory spikes** — conversions run in short-lived worker processes, so processing huge photos, PDFs, or videos never leaves the daemon bloated.
- **Offline & private** — files stay on your machine. Nothing is uploaded, and there is no telemetry.
- **Linux-first** — designed natively for Wayland and X11, starting with KDE Plasma 6 Wayland.

---

## Planned Features

- **Radial donut menu at your cursor** — hold a modifier key (e.g., `Ctrl`), drag files from your file manager, and drop them onto a format slice. Only valid targets for the dragged files appear.
- **Two-sided donuts** — press `Tab` or scroll the mouse wheel while the menu is open to flip between common formats and secondary formats/tools.
- **Automatic multi-step routing** — FileCast models converters as a weighted graph and automatically finds short conversion paths (up to 3 hops, e.g., `SVG → PNG → ICO` or `HWPX → PDF → PNG`).
- **Safe outputs by default** — saves next to the original without overwriting your source file; optional "replace original" moves the original to the Trash only after the conversion succeeds.
- **Batch & parallel jobs** — convert multiple files or mixed file types at once, with a progress ring on the donut.
- **Watch folders** — automatically convert files dropped into watched directories.
- **Simple text configuration** — settings live in a clean, readable file (`~/.config/filecast/config.toml`) initially, with a separate graphical settings window planned later (it won't run in the background, keeping idle RAM tiny).
- **Command-line interface** — shares the exact same engines, presets, and routing graph as the donut menu.

---

## Format Coverage (Long-Term Target)

The long-term goal is near-complete parity with Filee's **270+ formats**, built incrementally using a two-tier engine model:

- **Built-in (pure Rust, instant, zero extra installs):** common raster images, SVG rendering, archives (`zip`, `tar.*`), structured data (`json`, `yaml`, `toml`, `csv`, `xml`), Markdown/text, and basic PDF operations (merge, split, rotate, extract).
- **Optional external engines (spawned only when needed, 0 MB idle):** `ffmpeg`, ImageMagick (`magick`), `7z`, LibreOffice, Pandoc, Ghostscript, Calibre, Tesseract, and specialized tools for exotic formats.

Target categories include:

| Category | Examples |
|---|---|
| **Images** | JPG, PNG, WebP, AVIF, HEIC, JXL, TIFF, BMP, GIF, APNG, ICO, PSD, QOI, camera RAW, OpenEXR, DICOM |
| **Vector** | SVG, SVGZ, EPS, PS, AI, EMF, WMF, ODG, diagrams |
| **PDF** | Merge, split, page ranges, compress, flatten, rotate, convert to images / DOCX / XLSX / TXT / PPTX |
| **Documents** | DOCX, DOC, ODT, RTF, HWP/HWPX, EML/MSG, XPS |
| **Spreadsheets** | XLSX, XLS, XLSB, ODS, CSV, TSV, JSON |
| **Presentations** | PPTX, PPT, ODP, PDF, images, Markdown slides |
| **Text & Markup** | TXT, Markdown, HTML, LaTeX, reStructuredText, Org, AsciiDoc, Typst, EPUB |
| **E-books** | EPUB, MOBI, AZW3, FB2, CBZ, CBR |
| **Video & Audio** | MP4, MOV, MKV, WebM, AVI, GIF, MP3, M4A, WAV, FLAC, OGG, Opus, AAC |
| **Subtitles** | SRT, ASS/SSA, WebVTT, SMI, LRC, SUP (OCR) |
| **Archives** | ZIP, 7Z, RAR, TAR (GZ/BZ2/XZ/ZST), ISO |
| **CAD, 3D, Fonts & Geo** | DXF/DWG, TTF/OTF/WOFF/WOFF2, GLB/glTF/STL/OBJ/3MF/PLY, GeoJSON/KML/GPX/Shapefile |
| **Data** | JSON, JSONL, YAML, TOML, XML, vCard, iCalendar, palettes |

---

## Linux Display Server Support

Because Wayland restricts apps from reading global mouse/keyboard events or placing windows at arbitrary coordinates, FileCast isolates platform support cleanly per desktop environment:

| Environment | Donut Positioning | Trigger Mechanism |
|---|---|---|
| **KDE Plasma 6 (Wayland)** | Tiny KWin script centering on `workspace.cursorPos` | `evdev`/`libinput` drag gesture (opt-in `input` group), plus Dolphin right-click menu & portal hotkey |
| **X11 / XWayland** | Override-redirect transparent window at cursor | XInput2 / XRecord drag gesture (no special permissions) |
| **GNOME (Wayland)** | Companion Shell extension over private socket (planned) | Extension pointer events (no `input` group required) |
| **Hyprland** | Window rule (`cursor_x`, `cursor_y`) + layer-shell (planned) | `evdev`/`libinput` or compositor bind |
| **Fallback (all DEs)** | Centered / cursor-adjacent window | File manager context menu, Yazi plugin, `filecast` CLI |

---

## Planned CLI Usage

```sh
filecast convert photo.heic --to jpg
filecast convert *.png --to webp --quality 80 -o converted/
filecast routes svg ico
filecast engines
filecast show file1.png file2.pdf
filecast watch ~/Inbox --to pdf
```

---

## Performance Targets

| Metric | Target |
|---|---|
| Background daemon (`filecastd`) idle RAM | **1.5–3 MB RSS** (hard cap **< 10 MB**) |
| Donut menu open peak RAM | **4–8 MB RSS** (drops to 0 MB on close) |
| Trigger → first visible frame | **< 15 ms** |
| Memory growth after 20+ large jobs | **±1 MB** of idle baseline |
| Settings UI idle RAM (future) | **0 MB** (separate on-demand binary) |

---

## Documentation

- [ARCHITECTURE.md](ARCHITECTURE.md) — system design, memory budget, multi-process model, routing graph, Linux Wayland/X11 integration, workspace layout, and phased roadmap.

---

## Inspiration & Credits

Inspired by [Filee](https://github.com/KnifeLemon/Filee) by Myeonggu Kim (KnifeLemon) and contributors. FileCast is an independent Rust reimplementation focused on minimal resource usage on Linux.

## License

TBD (MIT recommended to match Filee's spirit).
