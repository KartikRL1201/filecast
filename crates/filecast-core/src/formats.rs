use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::Read;
use std::path::Path;

/// Pseudo format representing an extracted folder or directory target.
pub const FORMAT_FOLDER: &str = "folder";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FormatCategory {
    Image,
    Vector,
    Pdf,
    Document,
    Spreadsheet,
    Presentation,
    Hwp,
    Text,
    Ebook,
    Video,
    Audio,
    Subtitle,
    Archive,
    Cad,
    Font,
    Data,
    Model3d,
    Geo,
    Special,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileFormat {
    pub id: &'static str,
    pub name: &'static str,
    pub category: FormatCategory,
    pub extensions: &'static [&'static str],
    pub writable: bool,
}

impl FileFormat {
    const fn new(
        id: &'static str,
        name: &'static str,
        category: FormatCategory,
        extensions: &'static [&'static str],
        writable: bool,
    ) -> Self {
        Self {
            id,
            name,
            category,
            extensions,
            writable,
        }
    }

    pub fn primary_extension(&self) -> &'static str {
        self.extensions.first().copied().unwrap_or(self.id)
    }
}

/// Central format registry inspired by Filee's taxonomy.
pub struct FormatRegistry;

impl FormatRegistry {
    pub const ALL: &'static [FileFormat] = &[
        // Special
        FileFormat::new(FORMAT_FOLDER, "Folder", FormatCategory::Special, &[], true),
        // Raster images
        FileFormat::new("png", "PNG", FormatCategory::Image, &["png", "png_large"], true),
        FileFormat::new(
            "jpg",
            "JPEG",
            FormatCategory::Image,
            &["jpg", "jpeg", "jpe", "jfif", "jif"],
            true,
        ),
        FileFormat::new("webp", "WebP", FormatCategory::Image, &["webp"], true),
        FileFormat::new("avif", "AVIF", FormatCategory::Image, &["avif"], true),
        FileFormat::new(
            "heic",
            "HEIC",
            FormatCategory::Image,
            &["heic", "heif", "hif"],
            true,
        ),
        FileFormat::new("jxl", "JPEG XL", FormatCategory::Image, &["jxl"], true),
        FileFormat::new(
            "jp2",
            "JPEG 2000",
            FormatCategory::Image,
            &["jp2", "j2k", "jpf", "jpx"],
            true,
        ),
        FileFormat::new("tiff", "TIFF", FormatCategory::Image, &["tiff", "tif"], true),
        FileFormat::new("bmp", "BMP", FormatCategory::Image, &["bmp", "dib"], true),
        FileFormat::new("gif", "GIF", FormatCategory::Image, &["gif"], true),
        FileFormat::new("apng", "APNG", FormatCategory::Image, &["apng"], true),
        FileFormat::new("ico", "ICO", FormatCategory::Image, &["ico"], true),
        FileFormat::new("icns", "ICNS", FormatCategory::Image, &["icns"], true),
        FileFormat::new("qoi", "QOI", FormatCategory::Image, &["qoi"], true),
        FileFormat::new("tga", "TGA", FormatCategory::Image, &["tga", "icb", "vda"], true),
        FileFormat::new(
            "ppm",
            "PNM/PPM",
            FormatCategory::Image,
            &["ppm", "pgm", "pbm", "pnm"],
            true,
        ),
        FileFormat::new("dds", "DDS", FormatCategory::Image, &["dds"], true),
        FileFormat::new("pcx", "PCX", FormatCategory::Image, &["pcx"], true),
        FileFormat::new("xpm", "XPM", FormatCategory::Image, &["xpm"], true),
        FileFormat::new("xbm", "XBM", FormatCategory::Image, &["xbm"], true),
        FileFormat::new("pam", "PAM", FormatCategory::Image, &["pam"], true),
        FileFormat::new("pfm", "PFM", FormatCategory::Image, &["pfm"], true),
        FileFormat::new("sgi", "SGI", FormatCategory::Image, &["sgi", "rgb", "rgba"], true),
        FileFormat::new("ras", "Sun Raster", FormatCategory::Image, &["ras", "sun"], true),
        FileFormat::new("miff", "MIFF", FormatCategory::Image, &["miff"], true),
        FileFormat::new("wbmp", "WBMP", FormatCategory::Image, &["wbmp"], true),
        FileFormat::new("mng", "MNG", FormatCategory::Image, &["mng"], true),
        FileFormat::new("cur", "CUR", FormatCategory::Image, &["cur"], true),
        FileFormat::new("hdr", "Radiance HDR", FormatCategory::Image, &["hdr"], true),
        FileFormat::new("exr", "OpenEXR", FormatCategory::Image, &["exr"], false),
        FileFormat::new("pcd", "Photo CD", FormatCategory::Image, &["pcd"], false),
        FileFormat::new("ff", "Farbfeld", FormatCategory::Image, &["ff"], true),
        FileFormat::new("psd", "PSD", FormatCategory::Image, &["psd"], true),
        FileFormat::new("psb", "PSB", FormatCategory::Image, &["psb"], true),
        FileFormat::new("xcf", "GIMP XCF", FormatCategory::Image, &["xcf"], false),
        FileFormat::new("kra", "Krita (KRA)", FormatCategory::Image, &["kra", "kra~"], false),
        FileFormat::new("livp", "Live Photo (LIVP)", FormatCategory::Image, &["livp"], false),
        FileFormat::new("dcm", "DICOM", FormatCategory::Image, &["dcm", "dicom"], false),
        FileFormat::new(
            "raw",
            "Camera RAW",
            FormatCategory::Image,
            &[
                "dng", "cr2", "cr3", "nef", "nrw", "arw", "orf", "rw2", "raf", "pef", "srw", "raw",
            ],
            false,
        ),
        // Vector
        FileFormat::new("svg", "SVG", FormatCategory::Vector, &["svg"], true),
        FileFormat::new("svgz", "SVGZ", FormatCategory::Vector, &["svgz"], true),
        FileFormat::new("eps", "EPS", FormatCategory::Vector, &["eps", "epsf", "epsi"], true),
        FileFormat::new("ps", "PostScript", FormatCategory::Vector, &["ps"], true),
        FileFormat::new("ai", "Adobe Illustrator", FormatCategory::Vector, &["ai"], false),
        FileFormat::new("emf", "EMF", FormatCategory::Vector, &["emf"], true),
        FileFormat::new("wmf", "WMF", FormatCategory::Vector, &["wmf"], true),
        FileFormat::new("odg", "ODG", FormatCategory::Vector, &["odg"], true),
        FileFormat::new("fodg", "FODG", FormatCategory::Vector, &["fodg"], true),
        FileFormat::new("cdr", "CorelDRAW (CDR)", FormatCategory::Vector, &["cdr"], false),
        FileFormat::new("cgm", "CGM", FormatCategory::Vector, &["cgm"], false),
        FileFormat::new("vsd", "Visio (VSD/VSDX)", FormatCategory::Vector, &["vsd", "vsdx"], false),
        FileFormat::new("canvas", "Obsidian Canvas", FormatCategory::Vector, &["canvas"], false),
        // PDF
        FileFormat::new("pdf", "PDF", FormatCategory::Pdf, &["pdf"], true),
        // Documents
        FileFormat::new("docx", "Word (DOCX)", FormatCategory::Document, &["docx"], true),
        FileFormat::new("doc", "Word (DOC)", FormatCategory::Document, &["doc"], false),
        FileFormat::new("odt", "ODT", FormatCategory::Document, &["odt"], true),
        FileFormat::new("fodt", "FODT", FormatCategory::Document, &["fodt"], true),
        FileFormat::new("ott", "OTT", FormatCategory::Document, &["ott"], true),
        FileFormat::new("docm", "Word (DOCM)", FormatCategory::Document, &["docm"], false),
        FileFormat::new("dotm", "Word Template (DOTM)", FormatCategory::Document, &["dotm"], false),
        FileFormat::new("dotx", "Word Template (DOTX)", FormatCategory::Document, &["dotx"], false),
        FileFormat::new("dot", "Word Template (DOT)", FormatCategory::Document, &["dot"], false),
        FileFormat::new("sdw", "StarWriter (SDW)", FormatCategory::Document, &["sdw"], false),
        FileFormat::new("cwk", "ClarisWorks (CWK)", FormatCategory::Document, &["cwk"], false),
        FileFormat::new("mcw", "MacWrite (MCW)", FormatCategory::Document, &["mcw"], false),
        FileFormat::new("602", "T602 Document", FormatCategory::Document, &["602"], false),
        FileFormat::new("psw", "Pocket Word (PSW)", FormatCategory::Document, &["psw"], false),
        FileFormat::new("pub", "Publisher (PUB)", FormatCategory::Document, &["pub"], false),
        FileFormat::new("rtf", "RTF", FormatCategory::Document, &["rtf"], true),
        FileFormat::new("wps", "WPS Document", FormatCategory::Document, &["wps"], false),
        FileFormat::new("wpd", "WordPerfect", FormatCategory::Document, &["wpd"], false),
        FileFormat::new("abw", "AbiWord", FormatCategory::Document, &["abw"], false),
        FileFormat::new("lwp", "Lotus Word Pro", FormatCategory::Document, &["lwp"], false),
        FileFormat::new("pages", "Apple Pages", FormatCategory::Document, &["pages"], false),
        FileFormat::new("eml", "Email (EML)", FormatCategory::Document, &["eml"], true),
        FileFormat::new("msg", "Outlook MSG", FormatCategory::Document, &["msg"], false),
        FileFormat::new("pst", "Outlook PST", FormatCategory::Document, &["pst"], false),
        // Spreadsheets
        FileFormat::new("xlsx", "Excel (XLSX)", FormatCategory::Spreadsheet, &["xlsx"], true),
        FileFormat::new("xlsm", "Excel (XLSM)", FormatCategory::Spreadsheet, &["xlsm"], false),
        FileFormat::new("xltx", "Excel Template (XLTX)", FormatCategory::Spreadsheet, &["xltx"], false),
        FileFormat::new("xlt", "Excel Template (XLT)", FormatCategory::Spreadsheet, &["xlt"], true),
        FileFormat::new("xlsb", "Excel (XLSB)", FormatCategory::Spreadsheet, &["xlsb"], false),
        FileFormat::new("xls", "Excel (XLS)", FormatCategory::Spreadsheet, &["xls"], false),
        FileFormat::new("ods", "ODS", FormatCategory::Spreadsheet, &["ods"], true),
        FileFormat::new("ots", "OTS", FormatCategory::Spreadsheet, &["ots"], true),
        FileFormat::new("fods", "FODS", FormatCategory::Spreadsheet, &["fods"], true),
        FileFormat::new("tsv", "TSV", FormatCategory::Spreadsheet, &["tsv"], true),
        FileFormat::new("et", "WPS Spreadsheets", FormatCategory::Spreadsheet, &["et"], false),
        FileFormat::new("sdc", "StarCalc (SDC)", FormatCategory::Spreadsheet, &["sdc"], false),
        FileFormat::new("numbers", "Apple Numbers", FormatCategory::Spreadsheet, &["numbers"], false),
        // Presentations
        FileFormat::new(
            "pptx",
            "PowerPoint (PPTX)",
            FormatCategory::Presentation,
            &["pptx"],
            true,
        ),
        FileFormat::new("pptm", "PowerPoint (PPTM)", FormatCategory::Presentation, &["pptm"], false),
        FileFormat::new("potm", "PowerPoint Template (POTM)", FormatCategory::Presentation, &["potm"], false),
        FileFormat::new("potx", "PowerPoint Template (POTX)", FormatCategory::Presentation, &["potx"], false),
        FileFormat::new("ppsm", "PowerPoint Show (PPSM)", FormatCategory::Presentation, &["ppsm"], false),
        FileFormat::new("ppsx", "PowerPoint Show (PPSX)", FormatCategory::Presentation, &["ppsx"], false),
        FileFormat::new("dps", "WPS Presentation (DPS)", FormatCategory::Presentation, &["dps"], false),
        FileFormat::new("sda", "StarImpress (SDA)", FormatCategory::Presentation, &["sda"], false),
        FileFormat::new("ppt", "PowerPoint (PPT)", FormatCategory::Presentation, &["ppt"], false),
        FileFormat::new("odp", "ODP", FormatCategory::Presentation, &["odp"], true),
        FileFormat::new("otp", "OTP", FormatCategory::Presentation, &["otp"], true),
        FileFormat::new("fodp", "FODP", FormatCategory::Presentation, &["fodp"], true),
        FileFormat::new("key", "Apple Keynote", FormatCategory::Presentation, &["key"], false),
        // HWP
        FileFormat::new("hwp", "HWP", FormatCategory::Hwp, &["hwp"], true),
        FileFormat::new("hwpx", "HWPX", FormatCategory::Hwp, &["hwpx"], true),
        // Text & markup
        FileFormat::new("txt", "Plain Text", FormatCategory::Text, &["txt", "log"], true),
        FileFormat::new(
            "md",
            "Markdown",
            FormatCategory::Text,
            &["md", "markdown", "mdown"],
            true,
        ),
        FileFormat::new("html", "HTML", FormatCategory::Text, &["html", "htm"], true),
        FileFormat::new("rst", "reStructuredText", FormatCategory::Text, &["rst"], true),
        FileFormat::new("tex", "LaTeX", FormatCategory::Text, &["tex", "latex"], true),
        FileFormat::new("org", "Org Mode", FormatCategory::Text, &["org"], true),
        FileFormat::new("adoc", "AsciiDoc", FormatCategory::Text, &["adoc", "asciidoc"], true),
        FileFormat::new("typ", "Typst", FormatCategory::Text, &["typ"], true),
        FileFormat::new("mediawiki", "MediaWiki", FormatCategory::Text, &["mediawiki", "wiki"], true),
        FileFormat::new("dbk", "DocBook", FormatCategory::Text, &["dbk", "docbook"], true),
        FileFormat::new("ipynb", "Jupyter Notebook", FormatCategory::Text, &["ipynb"], true),
        FileFormat::new("textile", "Textile", FormatCategory::Text, &["textile"], true),
        FileFormat::new("man", "Man Page", FormatCategory::Text, &["man", "1"], true),
        FileFormat::new("opml", "OPML", FormatCategory::Text, &["opml"], true),
        // E-books
        FileFormat::new("epub", "EPUB", FormatCategory::Ebook, &["epub"], true),
        FileFormat::new("mobi", "MOBI", FormatCategory::Ebook, &["mobi"], true),
        FileFormat::new("azw3", "AZW3", FormatCategory::Ebook, &["azw3"], true),
        FileFormat::new("azw", "AZW", FormatCategory::Ebook, &["azw"], false),
        FileFormat::new("azw4", "AZW4", FormatCategory::Ebook, &["azw4"], false),
        FileFormat::new("prc", "PRC", FormatCategory::Ebook, &["prc"], false),
        FileFormat::new("fb2", "FB2", FormatCategory::Ebook, &["fb2"], true),
        FileFormat::new("lit", "LIT", FormatCategory::Ebook, &["lit"], false),
        FileFormat::new("lrf", "LRF", FormatCategory::Ebook, &["lrf"], false),
        FileFormat::new("chm", "CHM", FormatCategory::Ebook, &["chm"], false),
        FileFormat::new("pdb", "PDB", FormatCategory::Ebook, &["pdb"], false),
        FileFormat::new("pml", "PML", FormatCategory::Ebook, &["pml"], false),
        FileFormat::new("rb", "Rocket eBook", FormatCategory::Ebook, &["rb"], false),
        FileFormat::new("snb", "SNB", FormatCategory::Ebook, &["snb"], false),
        FileFormat::new("tcr", "TCR", FormatCategory::Ebook, &["tcr"], false),
        FileFormat::new("oeb", "OEB", FormatCategory::Ebook, &["oeb"], false),
        FileFormat::new("htmlz", "HTMLZ", FormatCategory::Ebook, &["htmlz"], true),
        FileFormat::new("txtz", "TXTZ", FormatCategory::Ebook, &["txtz"], true),
        FileFormat::new("cbz", "CBZ", FormatCategory::Ebook, &["cbz"], true),
        FileFormat::new("cbr", "CBR", FormatCategory::Ebook, &["cbr"], false),
        FileFormat::new("cb7", "CB7", FormatCategory::Ebook, &["cb7"], false),
        FileFormat::new("cbt", "CBT", FormatCategory::Ebook, &["cbt"], false),
        FileFormat::new("cbc", "CBC", FormatCategory::Ebook, &["cbc"], false),
        // Video
        FileFormat::new("mp4", "MP4", FormatCategory::Video, &["mp4", "m4v"], true),
        FileFormat::new("mov", "MOV", FormatCategory::Video, &["mov"], true),
        FileFormat::new("mkv", "MKV", FormatCategory::Video, &["mkv"], true),
        FileFormat::new("webm", "WebM", FormatCategory::Video, &["webm"], true),
        FileFormat::new("avi", "AVI", FormatCategory::Video, &["avi"], true),
        FileFormat::new("wmv", "WMV", FormatCategory::Video, &["wmv"], false),
        FileFormat::new("flv", "FLV", FormatCategory::Video, &["flv"], false),
        FileFormat::new("mpeg", "MPEG", FormatCategory::Video, &["mpeg"], true),
        FileFormat::new("mpg", "MPG", FormatCategory::Video, &["mpg"], true),
        FileFormat::new("mod", "MOD Video", FormatCategory::Video, &["mod"], false),
        FileFormat::new("h264", "H.264 Stream", FormatCategory::Video, &["h264", "264"], true),
        FileFormat::new("h265", "H.265/HEVC Stream", FormatCategory::Video, &["h265", "265"], true),
        FileFormat::new("flc", "FLC Animation", FormatCategory::Video, &["flc", "fli"], false),
        FileFormat::new("bik", "Bink Video", FormatCategory::Video, &["bik"], false),
        FileFormat::new("m4s", "DASH Segment (M4S)", FormatCategory::Video, &["m4s"], false),
        FileFormat::new("ts", "MPEG-TS", FormatCategory::Video, &["ts", "mts", "m2ts"], true),
        FileFormat::new("3gp", "3GP", FormatCategory::Video, &["3gp"], true),
        FileFormat::new("3g2", "3G2", FormatCategory::Video, &["3g2"], true),
        FileFormat::new("ogv", "OGV", FormatCategory::Video, &["ogv"], true),
        FileFormat::new("vob", "VOB", FormatCategory::Video, &["vob"], true),
        FileFormat::new("m2ts", "M2TS", FormatCategory::Video, &["m2ts"], true),
        FileFormat::new("mxf", "MXF", FormatCategory::Video, &["mxf"], true),
        FileFormat::new("dv", "DV", FormatCategory::Video, &["dv"], true),
        FileFormat::new("rm", "RealMedia", FormatCategory::Video, &["rm", "rmvb"], false),
        FileFormat::new("swf", "SWF", FormatCategory::Video, &["swf"], false),
        FileFormat::new("wtv", "Windows TV (WTV)", FormatCategory::Video, &["wtv"], false),
        FileFormat::new("m4v", "M4V", FormatCategory::Video, &["m4v"], true),
        FileFormat::new("asf", "ASF", FormatCategory::Video, &["asf"], true),
        // Audio
        FileFormat::new("mp3", "MP3", FormatCategory::Audio, &["mp3"], true),
        FileFormat::new("mp2", "MP2", FormatCategory::Audio, &["mp2"], true),
        FileFormat::new("m4a", "M4A", FormatCategory::Audio, &["m4a"], true),
        FileFormat::new("m4b", "M4B Audiobook", FormatCategory::Audio, &["m4b"], true),
        FileFormat::new("m4r", "M4R Ringtone", FormatCategory::Audio, &["m4r"], true),
        FileFormat::new("aac", "AAC", FormatCategory::Audio, &["aac"], true),
        FileFormat::new("wav", "WAV", FormatCategory::Audio, &["wav"], true),
        FileFormat::new("w64", "Wave64", FormatCategory::Audio, &["w64"], true),
        FileFormat::new("flac", "FLAC", FormatCategory::Audio, &["flac"], true),
        FileFormat::new("ogg", "OGG Vorbis", FormatCategory::Audio, &["ogg", "oga"], true),
        FileFormat::new("opus", "Opus", FormatCategory::Audio, &["opus"], true),
        FileFormat::new("spx", "Speex", FormatCategory::Audio, &["spx"], true),
        FileFormat::new("weba", "WebM Audio", FormatCategory::Audio, &["weba"], true),
        FileFormat::new("mka", "Matroska Audio", FormatCategory::Audio, &["mka"], true),
        FileFormat::new("wma", "WMA", FormatCategory::Audio, &["wma"], false),
        FileFormat::new("aiff", "AIFF", FormatCategory::Audio, &["aiff", "aif"], true),
        FileFormat::new("ac3", "AC3", FormatCategory::Audio, &["ac3"], true),
        FileFormat::new("eac3", "E-AC3", FormatCategory::Audio, &["eac3", "ec3"], true),
        FileFormat::new("dts", "DTS", FormatCategory::Audio, &["dts"], true),
        FileFormat::new("amr", "AMR", FormatCategory::Audio, &["amr"], true),
        FileFormat::new("ape", "Monkey's Audio", FormatCategory::Audio, &["ape"], false),
        FileFormat::new("wv", "WavPack", FormatCategory::Audio, &["wv"], true),
        FileFormat::new("tta", "TTA", FormatCategory::Audio, &["tta"], true),
        FileFormat::new("dsf", "DSD (DSF)", FormatCategory::Audio, &["dsf"], false),
        FileFormat::new("dff", "DSD (DFF)", FormatCategory::Audio, &["dff"], false),
        FileFormat::new("au", "AU", FormatCategory::Audio, &["au", "snd"], true),
        FileFormat::new("caf", "CAF", FormatCategory::Audio, &["caf"], true),
        FileFormat::new("voc", "Creative VOC", FormatCategory::Audio, &["voc"], true),
        FileFormat::new("mpc", "Musepack (MPC)", FormatCategory::Audio, &["mpc"], false),
        FileFormat::new("tak", "TAK Audio", FormatCategory::Audio, &["tak"], false),
        FileFormat::new("dss", "Digital Speech (DSS)", FormatCategory::Audio, &["dss"], false),
        FileFormat::new("qta", "QuickTime Audio", FormatCategory::Audio, &["qta"], false),
        FileFormat::new("xm", "FastTracker XM", FormatCategory::Audio, &["xm"], false),
        FileFormat::new("it", "Impulse Tracker IT", FormatCategory::Audio, &["it"], false),
        FileFormat::new("s3m", "ScreamTracker S3M", FormatCategory::Audio, &["s3m"], false),
        FileFormat::new("mid", "MIDI", FormatCategory::Audio, &["mid", "midi"], false),
        FileFormat::new("musicxml", "MusicXML", FormatCategory::Audio, &["musicxml", "mxl"], true),
        // Subtitles
        FileFormat::new("srt", "SRT", FormatCategory::Subtitle, &["srt"], true),
        FileFormat::new("ass", "ASS", FormatCategory::Subtitle, &["ass"], true),
        FileFormat::new("ssa", "SSA", FormatCategory::Subtitle, &["ssa"], true),
        FileFormat::new("vtt", "WebVTT", FormatCategory::Subtitle, &["vtt"], true),
        FileFormat::new("lrc", "LRC", FormatCategory::Subtitle, &["lrc"], true),
        FileFormat::new("smi", "SAMI", FormatCategory::Subtitle, &["smi"], false),
        FileFormat::new("ttml", "TTML", FormatCategory::Subtitle, &["ttml"], false),
        // Archives
        FileFormat::new("zip", "ZIP", FormatCategory::Archive, &["zip"], true),
        FileFormat::new("tar", "TAR", FormatCategory::Archive, &["tar"], true),
        FileFormat::new(
            "tar.gz",
            "TAR.GZ",
            FormatCategory::Archive,
            &["tar.gz", "tgz"],
            true,
        ),
        FileFormat::new(
            "tar.zst",
            "TAR.ZST",
            FormatCategory::Archive,
            &["tar.zst", "tzst"],
            true,
        ),
        FileFormat::new("gz", "GZIP", FormatCategory::Archive, &["gz"], true),
        FileFormat::new("zst", "Zstandard", FormatCategory::Archive, &["zst"], true),
        FileFormat::new("7z", "7-Zip", FormatCategory::Archive, &["7z"], true),
        FileFormat::new("rar", "RAR", FormatCategory::Archive, &["rar"], false),
        FileFormat::new("tar.bz2", "TAR.BZ2", FormatCategory::Archive, &["tar.bz2", "tbz2"], true),
        FileFormat::new("tar.xz", "TAR.XZ", FormatCategory::Archive, &["tar.xz", "txz"], true),
        FileFormat::new("bz2", "BZIP2", FormatCategory::Archive, &["bz2"], true),
        FileFormat::new("xz", "XZ", FormatCategory::Archive, &["xz"], true),
        FileFormat::new("cab", "CAB", FormatCategory::Archive, &["cab"], false),
        FileFormat::new("dmg", "DMG", FormatCategory::Archive, &["dmg"], false),
        FileFormat::new("msi", "MSI", FormatCategory::Archive, &["msi"], false),
        FileFormat::new("cpio", "CPIO", FormatCategory::Archive, &["cpio"], false),
        FileFormat::new("deb", "DEB", FormatCategory::Archive, &["deb"], false),
        FileFormat::new("rpm", "RPM", FormatCategory::Archive, &["rpm"], false),
        FileFormat::new("jar", "JAR", FormatCategory::Archive, &["jar"], false),
        FileFormat::new("nupkg", "NuGet (NUPKG)", FormatCategory::Archive, &["nupkg"], false),
        FileFormat::new("apks", "Android APKS", FormatCategory::Archive, &["apks", "xapk", "apkm"], false),
        FileFormat::new("tgz", "TGZ", FormatCategory::Archive, &["tgz"], true),
        FileFormat::new("tbz2", "TBZ2", FormatCategory::Archive, &["tbz2"], true),
        FileFormat::new("txz", "TXZ", FormatCategory::Archive, &["txz"], true),
        FileFormat::new("tzst", "TZST", FormatCategory::Archive, &["tzst"], true),
        FileFormat::new("lzma", "LZMA", FormatCategory::Archive, &["lzma"], false),
        FileFormat::new("z", "Unix Compress (Z)", FormatCategory::Archive, &["z"], false),
        FileFormat::new("lha", "LHA/LZH", FormatCategory::Archive, &["lha", "lzh"], false),
        FileFormat::new("arj", "ARJ", FormatCategory::Archive, &["arj"], false),
        FileFormat::new("img", "Disk Image (IMG)", FormatCategory::Archive, &["img"], false),
        FileFormat::new("zxp", "Adobe ZXP", FormatCategory::Archive, &["zxp"], false),
        FileFormat::new("aab", "Android AAB", FormatCategory::Archive, &["aab"], false),
        FileFormat::new("msix", "Windows MSIX", FormatCategory::Archive, &["msix", "appx"], false),
        FileFormat::new("mcpack", "Minecraft Pack", FormatCategory::Archive, &["mcpack"], false),
        FileFormat::new("mcaddon", "Minecraft Addon", FormatCategory::Archive, &["mcaddon"], false),
        FileFormat::new("mcworld", "Minecraft World", FormatCategory::Archive, &["mcworld"], false),
        FileFormat::new("mctemplate", "Minecraft Template", FormatCategory::Archive, &["mctemplate"], false),
        FileFormat::new("mrpack", "Modrinth Pack", FormatCategory::Archive, &["mrpack"], false),
        FileFormat::new("iso", "ISO", FormatCategory::Archive, &["iso"], true),
        // Data
        FileFormat::new("json", "JSON", FormatCategory::Data, &["json"], true),
        FileFormat::new("jsonl", "JSON Lines", FormatCategory::Data, &["jsonl", "ndjson"], true),
        FileFormat::new("yaml", "YAML", FormatCategory::Data, &["yaml", "yml"], true),
        FileFormat::new("toml", "TOML", FormatCategory::Data, &["toml"], true),
        FileFormat::new("xml", "XML", FormatCategory::Data, &["xml"], true),
        FileFormat::new("csv", "CSV", FormatCategory::Data, &["csv"], true),
        FileFormat::new("gpl", "GIMP Palette", FormatCategory::Data, &["gpl"], true),
        FileFormat::new("act", "Adobe Color Table", FormatCategory::Data, &["act"], true),
        FileFormat::new("pal", "Color Palette (PAL)", FormatCategory::Data, &["pal"], false),
        FileFormat::new("vcf", "vCard (VCF)", FormatCategory::Data, &["vcf", "vcard"], true),
        FileFormat::new("ics", "iCalendar (ICS)", FormatCategory::Data, &["ics", "ical"], true),
        FileFormat::new("har", "HTTP Archive (HAR)", FormatCategory::Data, &["har"], false),
        FileFormat::new("fasta", "FASTA", FormatCategory::Data, &["fasta", "fa", "fna"], true),
        FileFormat::new("nex", "NEXUS", FormatCategory::Data, &["nex", "nexus"], true),
        FileFormat::new("phy", "PHYLIP", FormatCategory::Data, &["phy", "phylip"], true),
        // CAD
        FileFormat::new("dxf", "DXF", FormatCategory::Cad, &["dxf"], true),
        FileFormat::new("dwg", "DWG", FormatCategory::Cad, &["dwg"], true),
        // Fonts
        FileFormat::new("ttf", "TTF", FormatCategory::Font, &["ttf"], true),
        FileFormat::new("otf", "OTF", FormatCategory::Font, &["otf"], true),
        FileFormat::new("woff", "WOFF", FormatCategory::Font, &["woff"], true),
        FileFormat::new("woff2", "WOFF2", FormatCategory::Font, &["woff2"], true),
        // 3D models
        FileFormat::new("glb", "GLB", FormatCategory::Model3d, &["glb"], true),
        FileFormat::new("gltf", "glTF", FormatCategory::Model3d, &["gltf"], true),
        FileFormat::new("stl", "STL", FormatCategory::Model3d, &["stl"], true),
        FileFormat::new("obj", "OBJ", FormatCategory::Model3d, &["obj"], true),
        FileFormat::new("ply", "PLY", FormatCategory::Model3d, &["ply"], true),
        FileFormat::new("fbx", "FBX", FormatCategory::Model3d, &["fbx"], false),
        // Geo
        FileFormat::new("geojson", "GeoJSON", FormatCategory::Geo, &["geojson"], true),
        FileFormat::new("kml", "KML", FormatCategory::Geo, &["kml"], true),
        FileFormat::new("kmz", "KMZ", FormatCategory::Geo, &["kmz"], false),
        FileFormat::new("shp", "Shapefile (SHP)", FormatCategory::Geo, &["shp"], false),
        FileFormat::new("gpkg", "GeoPackage (GPKG)", FormatCategory::Geo, &["gpkg"], false),
        FileFormat::new("gpx", "GPX", FormatCategory::Geo, &["gpx"], true),
    ];

    pub fn by_id(id: &str) -> Option<&'static FileFormat> {
        let norm = id.trim().trim_start_matches('.').to_ascii_lowercase();
        Self::ALL.iter().find(|f| f.id == norm)
    }

    pub fn by_extension(ext: &str) -> Option<&'static FileFormat> {
        let norm = ext.trim().trim_start_matches('.').to_ascii_lowercase();
        Self::ALL
            .iter()
            .find(|f| f.extensions.contains(&norm.as_str()))
    }

    /// Resolves a format from either a format ID or an extension alias (e.g., `"jpeg"` -> `"jpg"`).
    pub fn resolve(name: &str) -> Option<&'static FileFormat> {
        let norm = name.trim().trim_start_matches('.').to_ascii_lowercase();
        Self::by_id(&norm).or_else(|| Self::by_extension(&norm))
    }

    /// Extracts compound extensions such as `tar.gz`, `tar.zst`, `tar.bz2`, `tar.xz` before
    /// falling back to the final path extension.
    pub fn extension_of(path: &Path) -> Option<String> {
        let file_name = path.file_name()?.to_str()?.to_ascii_lowercase();
        for compound in [".tar.gz", ".tar.zst", ".tar.bz2", ".tar.xz"] {
            if file_name.ends_with(compound) {
                return Some(compound[1..].to_string());
            }
        }
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        if ext.is_empty() { None } else { Some(ext) }
    }
}

/// Identifies common binary formats purely from their leading magic bytes.
pub fn sniff_bytes(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() >= 8 && bytes[..8] == [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A] {
        return Some("png");
    }
    if bytes.len() >= 3 && bytes[..3] == [0xFF, 0xD8, 0xFF] {
        return Some("jpg");
    }
    if bytes.len() >= 6 && (&bytes[..6] == b"GIF87a" || &bytes[..6] == b"GIF89a") {
        return Some("gif");
    }
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("webp");
    }
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WAVE" {
        return Some("wav");
    }
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"AVI " {
        return Some("avi");
    }
    if bytes.len() >= 4 && &bytes[..4] == b"qoif" {
        return Some("qoi");
    }
    if bytes.len() >= 2 && &bytes[..2] == b"BM" && bytes.len() >= 14 {
        return Some("bmp");
    }
    if bytes.len() >= 4
        && (&bytes[..4] == b"II*\x00" || &bytes[..4] == b"MM\x00*" || &bytes[..4] == b"II+\x00")
    {
        return Some("tiff");
    }
    if bytes.len() >= 4 && &bytes[..4] == [0x00, 0x00, 0x01, 0x00] {
        return Some("ico");
    }
    if bytes.len() >= 5 && &bytes[..5] == b"%PDF-" {
        return Some("pdf");
    }
    if bytes.len() >= 4 && &bytes[..4] == b"fLaC" {
        return Some("flac");
    }
    if bytes.len() >= 4 && &bytes[..4] == b"OggS" {
        return Some("ogg");
    }
    if bytes.len() >= 3 && &bytes[..3] == b"ID3" {
        return Some("mp3");
    }
    if bytes.len() >= 4 && &bytes[..4] == [0x1A, 0x45, 0xDF, 0xA3] {
        return Some("mkv");
    }
    if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" {
        let brand = &bytes[8..12];
        if brand == b"avif" || brand == b"avis" {
            return Some("avif");
        }
        if matches!(brand, b"heic" | b"heix" | b"hevc" | b"hevx" | b"mif1" | b"msf1") {
            return Some("heic");
        }
        if brand == b"M4A " {
            return Some("m4a");
        }
        if brand == b"qt  " {
            return Some("mov");
        }
        return Some("mp4");
    }
    if bytes.len() >= 6 && bytes[..6] == [0x37, 0x7A, 0xBC, 0xAF, 0x27, 0x1C] {
        return Some("7z");
    }
    if bytes.len() >= 4 && bytes[..4] == [0x28, 0xB5, 0x2F, 0xFD] {
        return Some("zst");
    }
    if bytes.len() >= 2 && bytes[..2] == [0x1F, 0x8B] {
        return Some("gz");
    }
    if bytes.len() >= 4 && &bytes[..4] == b"8BPS" {
        return Some("psd");
    }
    if bytes.len() >= 4 && bytes[..4] == [b'P', b'K', 0x03, 0x04] {
        // ZIP-based container; extension refines docx/xlsx/pptx/epub/cbz/zip.
        return Some("zip");
    }
    if bytes.len() >= 262 && &bytes[257..262] == b"ustar" {
        return Some("tar");
    }
    None
}

/// Reads the leading bytes of `path` and sniffs its format signature.
pub fn sniff_format(path: &Path) -> Option<&'static str> {
    let mut file = File::open(path).ok()?;
    let mut buf = [0u8; 512];
    let n = file.read(&mut buf).ok()?;
    sniff_bytes(&buf[..n])
}

/// Two-stage detection: magic bytes first, with extension refinement for container formats
/// (e.g., ZIP-backed `.docx`/`.epub`/`.cbz`, `.tar.gz`, WebM vs MKV, SVG text).
pub fn detect_format(path: &Path) -> Option<&'static FileFormat> {
    if path.is_dir() {
        return FormatRegistry::by_id(FORMAT_FOLDER);
    }

    let ext_fmt = FormatRegistry::extension_of(path).and_then(|e| FormatRegistry::by_extension(&e));

    if let Some(sniffed_id) = sniff_format(path) {
        // Preserve specific container extensions when magic bytes identify a generic wrapper.
        if let Some(ext) = ext_fmt {
            let compatible_wrapper = matches!(
                (sniffed_id, ext.id),
                (
                    "zip",
                    "docx"
                        | "docm"
                        | "dotx"
                        | "dotm"
                        | "xlsx"
                        | "xlsm"
                        | "xltx"
                        | "pptx"
                        | "pptm"
                        | "potx"
                        | "potm"
                        | "ppsx"
                        | "ppsm"
                        | "odt"
                        | "ods"
                        | "odp"
                        | "odg"
                        | "ott"
                        | "ots"
                        | "otp"
                        | "epub"
                        | "cbz"
                        | "hwpx"
                        | "kra"
                        | "kmz"
                        | "livp"
                        | "zxp"
                        | "aab"
                        | "msix"
                        | "jar"
                        | "nupkg"
                        | "apks"
                        | "mcpack"
                        | "mcaddon"
                        | "mcworld"
                        | "mctemplate"
                        | "mrpack"
                ) | ("gz", "tar.gz" | "tgz" | "svgz")
                    | ("zst", "tar.zst" | "tzst")
                    | ("mkv", "webm")
                    | ("ogg", "opus" | "ogv" | "spx")
                    | ("tiff", "raw")
                    | ("mp4", "m4a" | "m4b" | "m4r" | "m4v" | "mov" | "3gp" | "3g2")
            );
            if compatible_wrapper {
                return Some(ext);
            }
        }
        return FormatRegistry::by_id(sniffed_id).or(ext_fmt);
    }

    ext_fmt
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_aliases_and_compound_extensions() {
        assert_eq!(FormatRegistry::resolve("jpeg").unwrap().id, "jpg");
        assert_eq!(FormatRegistry::resolve(".PNG").unwrap().id, "png");
        assert_eq!(FormatRegistry::resolve("yml").unwrap().id, "yaml");
        assert_eq!(
            FormatRegistry::extension_of(Path::new("/tmp/archive.TAR.GZ")).as_deref(),
            Some("tar.gz")
        );
        assert_eq!(
            FormatRegistry::extension_of(Path::new("/tmp/backup.tar.zst")).as_deref(),
            Some("tar.zst")
        );
    }

    #[test]
    fn sniffs_common_magic_headers() {
        assert_eq!(
            sniff_bytes(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]),
            Some("png")
        );
        assert_eq!(sniff_bytes(b"RIFF\x00\x00\x00\x00WEBP"), Some("webp"));
        assert_eq!(sniff_bytes(b"%PDF-1.7"), Some("pdf"));
        assert_eq!(sniff_bytes(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("jpg"));
        assert_eq!(sniff_bytes(b"\x00\x00\x00\x1cftypavif"), Some("avif"));
        assert_eq!(sniff_bytes(b"not a known header"), None);
    }

    #[test]
    fn magic_bytes_override_wrong_extension() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("actually_webp.jpg");
        std::fs::write(&path, b"RIFF\x10\x00\x00\x00WEBPVP8 ").unwrap();
        assert_eq!(detect_format(&path).unwrap().id, "webp");
    }

    #[test]
    fn zip_container_keeps_specific_extension() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("book.epub");
        std::fs::write(&path, [b'P', b'K', 0x03, 0x04, 0, 0, 0, 0]).unwrap();
        assert_eq!(detect_format(&path).unwrap().id, "epub");
    }
}
