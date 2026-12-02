//! `fmt_capabilities`: the static, honest statement of what this binary does. It is written by
//! hand beside the code it describes and lists the limits as prominently as the features.

use serde_json::{Value, json};

pub fn capabilities() -> Value {
    json!({
        "server": {
            "name": "fmtmcp",
            "title": "Format-aware MCP 2.0 (compiled parsers)",
            "version": env!("CARGO_PKG_VERSION"),
            "protocol": craft_mcp_server::PROTOCOL_VERSION,
            "roots": {
                "read": "every `path` must resolve inside a --read-root",
                "write": "`fmt_convert`'s `out` must resolve inside a --write-root; without one, conversion is refused",
                "traversal": "lexical `..`/absolute checks, then canonicalize; a symlink may not leave a root",
            },
        },
        "tools": [
            {"name": "fmt_detect", "reads": "path", "returns": "format, family, mime, evidence source, confidence, extension mismatch"},
            {"name": "fmt_inspect", "reads": "path", "returns": "per-family JSON summary"},
            {"name": "fmt_extract_text", "reads": "path, max_chars", "returns": "plain text"},
            {"name": "fmt_convert", "reads": "path", "writes": "out", "returns": "conversion report"},
            {"name": "fmt_capabilities", "reads": "nothing", "returns": "this document"},
        ],
        "detect": {
            "bytes": "craft-sniff (signatures) and craft-image-codecs (raster signatures)",
            "extension": "a small table for the families this server acts on; never invents support",
            "confidence": {
                "high": "a signature in the bytes",
                "medium": "ZIP/OOXML container in the bytes, refined by the extension",
                "low": "the extension only",
            },
        },
        "inspect": {
            "image": ["format", "width", "height", "channels", "bits_per_sample", "color_type", "palette colors", "decodability"],
            "psd": ["canvas width/height", "layer count", "layer groups", "channels", "depth", "colour mode", "PSD/PSB version"],
            "docx": [
                "paragraphs", "tables", "table rows", "headings and levels", "chars", "words", "sections", "core properties",
                "constructs (notes, comments, revisions, text_boxes, images, sections, fields, headers, footers)",
                "extractable (what the model holds versus what fmt_extract_text returns)",
            ],
            "xlsx": ["sheet names", "rows and columns per sheet", "merges", "defined names", "active tab"],
            "zip": ["entry count", "directory entries", "first 25 names", "duplicate-name flag"],
            "pdf": ["page count", "PDF version", "encryption", "document metadata"],
            "markdown": ["headings", "paragraphs", "tables", "chars", "words"],
            "html": ["headings", "paragraphs", "tables", "chars", "words"],
            "text": ["chars", "lines", "words", "UTF-8 validity"],
        },
        "extract_text": {
            "docx": "craft-wordmodel Document::plain_text (body story)",
            "markdown": "craft-markdown import -> word model -> plain_text",
            "html": "craft-html document import -> word model -> plain_text",
            "text": "the file decoded as UTF-8 (lossy, and said so)",
            "pdf": "NOT SUPPORTED: needs craft-pdf's interpreter (font/CMap decoding), which is not vendored",
        },
        "convert": {
            "image": "to any format this build writes: png, jpg, webp, bmp, gif, tiff, tga, ico, pnm, dds, qoi, exr, hdr, fits, dpx, cin, iff, jls, jxl",
            "docx": ["md", "txt", "html"],
            "markdown": ["md", "txt", "html"],
            "html": ["txt", "md"],
            "text": ["txt"],
            "refused": ["PSD (needs a compositing policy)", "PDF (write feature not vendored)", "XLSX", "ZIP"],
        },
        "drop_report": {
            "where": "fmt_convert results for DOCX, Markdown and HTML sources carry `dropped` and `report`; fmt_inspect's DOCX summary carries the same counts as `constructs`",
            "dropped": {
                "notes": "footnote/endnote stories in the word model",
                "comments": "comment entries (each has its own story)",
                "revisions": "distinct revision records (kind, author, date, move name); two changes stamped the same share one record",
                "text_boxes": "text-box stories",
                "images": "InlineObject::Image in the body story",
                "sections": "sections the model holds (section breaks plus the last section): page setup",
                "fields": "field results and FieldStart range-field markers in the body story",
                "headers": "header stories",
                "footers": "footer stories",
            },
            "carried": {
                "HTML": "body images are carried as data: URIs, so `images` is 0 for an HTML target",
                "Markdown": "an image is written as a placeholder ![alt](image.ext) link; its bytes are not extracted, so `images` counts it",
                "text": "no image can be carried",
                "all word-model targets": "notes, comments, revisions, text boxes, headers, footers and page setup have no representation in md/txt/html and are counted as dropped",
            },
            "report": "one sentence built from the counts, e.g. `2 notes, 1 comment and 3 tracked changes were not carried; images were not extracted`",
            "not_counted": [
                "tracked changes on table rows/cells and on paragraph/run marks the model keeps only as revision records: the model names no row/cell revision construct",
                "linked (external) pictures the reader could not fetch: the model records them as missing pictures, not as image objects",
                "content controls, bookmarks, OLE object payloads and custom XML: not in the dropped vocabulary (their text is carried where formats have a place for it)",
                "formatting an output format has no field for (bold in plain text, alignment, fonts): the drop report counts structures, not style details",
            ],
        },
        "limits": {
            "read_bytes": "256 MiB per file",
            "signature_head_bytes": 65536,
            "extract_text_default_max_chars": 20000,
            "extract_text_max_chars": 1000000,
            "request_line_bytes": 1 << 20,
        },
        "not_supported": [
            "OCR or text recognition of any kind",
            "rendering or rasterizing documents, PDF pages or PSD layers",
            "executing or following links, macros or embedded scripts",
            "network access of any kind (the server opens only the paths it is given)",
            "PDF text extraction",
            "PDF/PSD/XLSX/ZIP conversion",
            "HEIF/JPEG XL/AVIF decoding (codec features are off in this build; formats are still detected)",
            "font resolution or substitution",
        ],
        "honesty": [
            "A `cargo check` pass is not runtime correctness: the parsers are upstream code whose own tests were not run here.",
            "Heading counts are outline levels (own or through the style chain) plus the `HeadingN` style-id fallback, not a layout decision.",
            "WebP export uses EncodeOptions::default(), which is lossless (VP8L); losses are listed under `notes` from fidelity_warnings.",
            "Every result comes from the parser named in this document; nothing is guessed to look complete.",
            "The drop report counts what the craft-wordmodel Document actually holds; a construct the reader did not model cannot be counted, and `not_counted` names those cases instead of inventing a number.",
            "Markdown/HTML sources have no page setup: `sections` is 0 for them even though the imported model carries Word's default last section, because that section did not come from the source.",
            "Plain-text output flattens tracked changes rather than removing them: the text of a tracked deletion is still written (plain_text keeps it), but its revision identity is not carried, so `revisions` counts it as dropped.",
        ],
        "vendored": {
            "note": "crates copied from the storytold scrap library; SCRAP-*.md files keep provenance and licence",
            "crates": [
                "craft-mcp-server", "craft-sniff", "craft-image-codecs", "craft-docx", "craft-wordmodel",
                "craft-markdown", "craft-html", "craft-xlsx", "craft-zip", "craft-psd", "craft-pdf",
            ],
        },
    })
}
