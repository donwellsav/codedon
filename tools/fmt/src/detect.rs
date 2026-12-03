//! Format detection: bytes first (craft-sniff for containers/signatures, craft-image-codecs for
//! raster signatures), then the file extension. `fmt_detect` reports which source decided the
//! answer and how sure it can be, because a name is a weaker claim than a signature.

use serde_json::{Value, json};

/// The format families this server can act on. Detection still reports an honest format name for
/// formats it cannot inspect (e.g. a TAR archive named `x.tar`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    Image,
    Psd,
    Docx,
    Xlsx,
    Zip,
    Pdf,
    Markdown,
    Html,
    Text,
    Unknown,
}

impl Family {
    pub fn as_str(self) -> &'static str {
        match self {
            Family::Image => "image",
            Family::Psd => "psd",
            Family::Docx => "docx",
            Family::Xlsx => "xlsx",
            Family::Zip => "zip",
            Family::Pdf => "pdf",
            Family::Markdown => "markdown",
            Family::Html => "html",
            Family::Text => "text",
            Family::Unknown => "unknown",
        }
    }

    pub fn canonical_name(self) -> &'static str {
        match self {
            Family::Image => "image",
            Family::Psd => "PSD",
            Family::Docx => "DOCX",
            Family::Xlsx => "XLSX",
            Family::Zip => "ZIP",
            Family::Pdf => "PDF",
            Family::Markdown => "MARKDOWN",
            Family::Html => "HTML",
            Family::Text => "TEXT",
            Family::Unknown => "UNKNOWN",
        }
    }

    fn canonical_mime(self) -> Option<&'static str> {
        match self {
            Family::Docx => {
                Some("application/vnd.openxmlformats-officedocument.wordprocessingml.document")
            }
            Family::Xlsx => {
                Some("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet")
            }
            Family::Zip => Some("application/zip"),
            Family::Pdf => Some("application/pdf"),
            Family::Markdown | Family::Text => Some("text/plain"),
            Family::Html => Some("text/html"),
            Family::Psd => Some("image/vnd.adobe.photoshop"),
            Family::Image | Family::Unknown => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Detection {
    pub family: Family,
    /// Canonical format name: `PNG`, `DOCX`, `ZIP`, ...
    pub name: String,
    pub mime: Option<String>,
    /// Which evidence decided the answer, in the order it was used.
    pub by: Vec<&'static str>,
    /// `high` = signature, `medium` = container signature refined by extension, `low` = extension
    /// only, `none` = nothing was recognized.
    pub confidence: &'static str,
    pub extension: Option<String>,
    /// The extension names a different format than the bytes; the bytes win.
    pub extension_mismatch: bool,
    pub sniff: Option<String>,
    pub image_codec: Option<String>,
}

impl Detection {
    pub fn json(&self) -> Value {
        json!({
            "format": self.name,
            "family": self.family.as_str(),
            "mime": self.mime,
            "by": self.by,
            "confidence": self.confidence,
            "extension": self.extension,
            "extension_mismatch": self.extension_mismatch,
            "sniff": self.sniff,
            "image_codec": self.image_codec,
        })
    }
}

/// The extension of a file name, lowercase and without the dot.
pub fn extension_of(name: &str) -> Option<String> {
    let base = name.rsplit(['/', '\\']).next()?;
    let (stem, ext) = base.rsplit_once('.')?;
    if stem.is_empty() || ext.is_empty() {
        return None;
    }
    Some(ext.to_ascii_lowercase())
}

/// Everything this server knows about a container/office/text extension. Deliberately small: it
/// names only families the server acts on, so it never invents support.
pub fn from_extension(ext: &str) -> Option<(Family, &'static str)> {
    let ext = ext.trim_start_matches('.').to_ascii_lowercase();
    Some(match ext.as_str() {
        "png" | "apng" => (Family::Image, "PNG"),
        "jpg" | "jpeg" | "jpe" | "jfif" => (Family::Image, "JPEG"),
        "gif" => (Family::Image, "GIF"),
        "webp" => (Family::Image, "WebP"),
        "bmp" | "dib" => (Family::Image, "BMP"),
        "tif" | "tiff" => (Family::Image, "TIFF"),
        "psd" | "psb" => (Family::Psd, "PSD"),
        "docx" | "docm" | "dotx" | "dotm" => (Family::Docx, "DOCX"),
        "xlsx" | "xlsm" | "xltx" | "xltm" | "xlsb" => (Family::Xlsx, "XLSX"),
        "zip" => (Family::Zip, "ZIP"),
        "pdf" => (Family::Pdf, "PDF"),
        "md" | "markdown" | "mdown" | "mkd" => (Family::Markdown, "MARKDOWN"),
        "html" | "htm" | "xhtml" => (Family::Html, "HTML"),
        "txt" | "text" | "csv" | "tsv" => (Family::Text, "TEXT"),
        _ => return None,
    })
}

fn sniff_family(kind: craft_sniff::Kind) -> Family {
    use craft_sniff::Kind;
    match kind {
        Kind::Png | Kind::Jpeg | Kind::Gif | Kind::WebP | Kind::Bmp | Kind::Tiff => Family::Image,
        Kind::Psd => Family::Psd,
        Kind::Zip => Family::Zip,
        Kind::Pdf => Family::Pdf,
        _ => Family::Unknown,
    }
}

fn sniff_name(kind: craft_sniff::Kind) -> String {
    use craft_sniff::Kind;
    match kind {
        Kind::Png => "PNG".into(),
        Kind::Jpeg => "JPEG".into(),
        Kind::Gif => "GIF".into(),
        Kind::WebP => "WebP".into(),
        Kind::Bmp => "BMP".into(),
        Kind::Tiff => "TIFF".into(),
        Kind::Psd => "PSD".into(),
        Kind::Zip => "ZIP".into(),
        Kind::Pdf => "PDF".into(),
        other => other.extension().to_uppercase(),
    }
}

/// Detect a file's format from its leading bytes and its name.
pub fn detect(file_name: &str, head: &[u8]) -> Detection {
    let extension = extension_of(file_name);
    let by_ext = extension.as_deref().and_then(from_extension);
    let image = craft_image_codecs::detect(head);
    let sniff = craft_sniff::identify(head);

    let mut detection = Detection {
        family: Family::Unknown,
        name: "UNKNOWN".into(),
        mime: None,
        by: Vec::new(),
        confidence: "none",
        extension: extension.clone(),
        extension_mismatch: false,
        sniff: sniff.map(sniff_name),
        image_codec: image.map(|f| f.name().to_string()),
    };

    if let Some(format) = image {
        detection.family = Family::Image;
        detection.name = format.name().to_string();
        detection.mime = Some(format.mime_type().to_string());
        detection.by.push("bytes");
        detection.confidence = "high";
        if let Some((ext_family, _)) = by_ext
            && ext_family != Family::Image
        {
            detection.extension_mismatch = true;
        }
        return detection;
    }

    if let Some(kind) = sniff {
        let sniffed = sniff_family(kind);
        let container = matches!(kind, craft_sniff::Kind::Zip);
        // An OOXML package is a ZIP at the byte level; the extension is what states which document
        // model it holds, so that refinement is medium confidence and says so.
        if container
            && let Some((ext_family, ext_name)) = by_ext
            && matches!(ext_family, Family::Docx | Family::Xlsx)
        {
            detection.family = ext_family;
            detection.name = ext_name.to_string();
            detection.mime = ext_family.canonical_mime().map(str::to_string);
            detection.by.push("bytes:zip-container");
            detection.by.push("extension");
            detection.confidence = "medium";
            return detection;
        }
        detection.family = sniffed;
        detection.name = if sniffed == Family::Unknown {
            // The bytes are a known container the server does not act on (TAR, 7z, ...). Name it.
            sniff_name(kind)
        } else {
            sniff_name(kind)
        };
        detection.mime = Some(kind.mime_type().to_string());
        detection.by.push("bytes");
        detection.confidence = "high";
        if sniffed == Family::Unknown {
            detection.confidence = "high";
        }
        if let Some((ext_family, _)) = by_ext
            && ext_family != sniffed
            && sniffed != Family::Unknown
        {
            detection.extension_mismatch = true;
        }
        return detection;
    }

    if let Some((family, name)) = by_ext {
        detection.family = family;
        detection.name = name.to_string();
        detection.mime = family.canonical_mime().map(str::to_string);
        detection.by.push("extension");
        detection.confidence = "low";
    }
    detection
}

/// Whether `fmt_inspect` can report format-specific facts for this family.
pub fn inspect_supported(family: Family) -> bool {
    !matches!(family, Family::Unknown)
}

/// Whether `fmt_extract_text` has a plain-text path for this family.
pub fn extract_supported(family: Family) -> bool {
    matches!(
        family,
        Family::Docx | Family::Markdown | Family::Html | Family::Text
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extension_table_is_exact() {
        assert_eq!(from_extension("DOCX").map(|x| x.0), Some(Family::Docx));
        assert_eq!(from_extension(".png").map(|x| x.0), Some(Family::Image));
        assert_eq!(from_extension("tar"), None);
    }

    #[test]
    fn signature_beats_extension() {
        let png = [0x89u8, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
        let d = detect("notes.docx", &png);
        assert_eq!(d.family, Family::Image);
        assert_eq!(d.name, "PNG");
        assert!(d.extension_mismatch);
        assert_eq!(d.confidence, "high");
    }
}
