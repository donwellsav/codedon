//! Encoding detection, decode with lossy tracking, and encode with a mappability check.
//!
//! # The decision order (each step has one owner and one refusal)
//!
//! 1. **BOM** — `Encoding::for_bom` names the encoding and the BOM length. A UTF-8 BOM is part of
//!    the file and is re-emitted on save; it is never silently dropped.
//! 2. **Valid UTF-8** — the overwhelming majority of files; `chardetng` is never consulted.
//! 3. **ASCII-only** — also valid UTF-8, so step 2 has already accepted it.
//! 4. **BOM-less UTF-16** — **not guessed**: a NUL-lane heuristic returns
//!    [`DocumentError::Utf16WithoutBom`] so the UI can offer "open as UTF-16LE/BE" explicitly. The
//!    Encoding Standard only allows UTF-16 *with* a BOM, and guessing is how editors corrupt files.
//! 5. **Legacy detection** — `chardetng` with `Iso2022JpDetection::Deny` (a source file is not
//!    email; an ISO-2022-JP *guess* is a corruption risk) and `Utf8Detection::Allow` (the browser
//!    rule that denies UTF-8 detection exists for the web, not for a file editor; step 2 already
//!    proved the bytes are not valid UTF-8, so the detector cannot return UTF-8).
//! 6. **Decode** — `had_errors` becomes [`Detected::lossy`], which makes the buffer read-only.
//!
//! # `encoding_rs` replaces in both directions — this is the data-integrity rule
//!
//! `decode` turns malformed bytes into U+FFFD; `encode` turns unmappable characters into decimal
//! numeric character references (`&#9731;`). Both are *silent content corruption* if a save is
//! allowed to happen on top of them, so:
//!
//! - a lossy buffer is **read-only** until an explicit conversion;
//! - a legacy save is refused when any character is unmappable
//!   ([`DocumentError::Unmappable`]);
//! - **every** save re-decodes the bytes it just produced and compares them to the text
//!   ([`DocumentError::RoundTripMismatch`]) — the only honest way to promise "no truncation".
//!
//! # No UTF-16 encoder
//!
//! `encoding_rs` has no UTF-16 encoder (its *output* encoding for `UTF_16LE`/`UTF_16BE` is UTF-8),
//! so UTF-16 save is hand-written: `str::encode_utf16` plus the original BOM. Well-formed UTF-16 is
//! guaranteed by the document layer's surrogate refusal.

use chardetng::{EncodingDetector, Iso2022JpDetection, Utf8Detection};
use encoding_rs::{Encoding, UTF_8, UTF_16BE, UTF_16LE};

use crate::eol::EolMap;
use crate::error::DocumentError;

/// The bytes of a UTF-8 BOM.
const BOM_UTF8: &[u8] = &[0xEF, 0xBB, 0xBF];
/// The bytes of a UTF-16LE BOM.
const BOM_UTF16LE: &[u8] = &[0xFF, 0xFE];
/// The bytes of a UTF-16BE BOM.
const BOM_UTF16BE: &[u8] = &[0xFE, 0xFF];
/// How many bytes the UTF-16 lane heuristic inspects.
const UTF16_SNIFF_BYTES: usize = 8 * 1024;
/// The fraction of a byte lane that must be NUL before the content is called UTF-16-ish.
const NUL_LANE_THRESHOLD: f32 = 0.30;

/// The encodings a document can be in: UTF-8, UTF-16 with a BOM, or a WHATWG legacy encoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EncodingKind {
    /// UTF-8 (with or without its BOM; the BOM is [`Bom`], not part of the text).
    Utf8,
    /// UTF-16 little-endian (always with a BOM; BOM-less UTF-16 is refused).
    Utf16Le,
    /// UTF-16 big-endian (always with a BOM).
    Utf16Be,
    /// A WHATWG legacy encoding named by the canonical `encoding_rs` label (`"windows-1252"`,
    /// `"Shift_JIS"`, …). Writable only while every save re-encodes losslessly.
    Legacy {
        /// The canonical label (`Encoding::name()`).
        label: &'static str,
    },
}

impl EncodingKind {
    /// The canonical `encoding_rs` label, which is also the wire label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Utf8 => "utf-8",
            Self::Utf16Le => "utf-16le",
            Self::Utf16Be => "utf-16be",
            Self::Legacy { label } => label,
        }
    }

    /// Parse a wire label. Labels go through `encoding_rs`'s own label table, so every alias the
    /// WHATWG Encoding Standard accepts (`"utf8"`, `"latin1"`, `"shift-jis"`, …) normalises to the
    /// canonical form; an unknown label returns `None` (closed vocabulary).
    #[must_use]
    pub fn parse(label: &str) -> Option<Self> {
        match label {
            "utf-8" => Some(Self::Utf8),
            "utf-16le" => Some(Self::Utf16Le),
            "utf-16be" => Some(Self::Utf16Be),
            _ => {
                let encoding = Encoding::for_label(label.as_bytes())?;
                match encoding.name() {
                    "UTF-8" => Some(Self::Utf8),
                    "UTF-16LE" => Some(Self::Utf16Le),
                    "UTF-16BE" => Some(Self::Utf16Be),
                    name => Some(Self::Legacy { label: name }),
                }
            }
        }
    }

    /// The `encoding_rs` decoder/encoder for this kind.
    #[must_use]
    pub fn encoding(self) -> &'static Encoding {
        match self {
            Self::Utf8 => UTF_8,
            Self::Utf16Le => UTF_16LE,
            Self::Utf16Be => UTF_16BE,
            Self::Legacy { label } => Encoding::for_label(label.as_bytes()).unwrap_or(UTF_8),
        }
    }

    /// True for the two hand-encoded UTF-16 kinds.
    #[must_use]
    pub const fn is_utf16(self) -> bool {
        matches!(self, Self::Utf16Le | Self::Utf16Be)
    }

    /// True when saving needs the re-decode verification (every encoding except pure UTF-8).
    #[must_use]
    pub const fn needs_round_trip_check(self) -> bool {
        !matches!(self, Self::Utf8)
    }
}

/// A byte-order mark, kept as a document property so a save re-emits it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Bom {
    /// `EF BB BF`.
    Utf8,
    /// `FF FE`.
    Utf16Le,
    /// `FE FF`.
    Utf16Be,
}

impl Bom {
    /// The encoding this BOM announces.
    #[must_use]
    pub const fn encoding(self) -> EncodingKind {
        match self {
            Self::Utf8 => EncodingKind::Utf8,
            Self::Utf16Le => EncodingKind::Utf16Le,
            Self::Utf16Be => EncodingKind::Utf16Be,
        }
    }

    /// The BOM bytes.
    #[must_use]
    pub const fn bytes(self) -> &'static [u8] {
        match self {
            Self::Utf8 => BOM_UTF8,
            Self::Utf16Le => BOM_UTF16LE,
            Self::Utf16Be => BOM_UTF16BE,
        }
    }

    /// The wire label (`"utf-8"`, `"utf-16le"`, `"utf-16be"`).
    #[must_use]
    pub const fn label(self) -> &'static str {
        self.encoding().label()
    }

    /// Parse a wire label.
    #[must_use]
    pub const fn parse(label: &str) -> Option<Self> {
        match label.as_bytes() {
            b"utf-8" => Some(Self::Utf8),
            b"utf-16le" => Some(Self::Utf16Le),
            b"utf-16be" => Some(Self::Utf16Be),
            _ => None,
        }
    }
}

/// The result of decoding a file: the normalized text, the original EOL map, the encoding decision
/// and whether the decode had to replace anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Detected {
    /// The text with every terminator normalized to `'\n'` (the form the editor sees).
    pub text: String,
    /// The document's original terminator runs.
    pub eol: EolMap,
    /// The encoding the bytes were decoded from.
    pub encoding: EncodingKind,
    /// The BOM, if the file had one.
    pub bom: Option<Bom>,
    /// True when decoding replaced malformed bytes with U+FFFD; such a buffer is read-only.
    pub lossy: bool,
}

impl Detected {
    /// The number of logical lines (terminators + 1).
    #[must_use]
    pub fn line_count(&self) -> u64 {
        EolMap::line_count(self.eol.terminator_count())
    }
}

/// Find a BOM at the start of `bytes`.
#[must_use]
pub fn bom_of(bytes: &[u8]) -> Option<(Bom, usize)> {
    if bytes.starts_with(BOM_UTF8) {
        Some((Bom::Utf8, BOM_UTF8.len()))
    } else if bytes.starts_with(BOM_UTF16LE) {
        Some((Bom::Utf16Le, BOM_UTF16LE.len()))
    } else if bytes.starts_with(BOM_UTF16BE) {
        Some((Bom::Utf16Be, BOM_UTF16BE.len()))
    } else {
        None
    }
}

/// Detect and decode a file's bytes.
///
/// The returned text is normalized (terminators → `'\n'`); [`Detected::eol`] carries the original
/// terminators. Inputs the crate will not open (binary, BOM-less UTF-16, an encoding
/// `encoding_rs` cannot construct) are errors, never guesses.
pub fn detect(bytes: &[u8]) -> Result<Detected, DocumentError> {
    // 1. BOM: the encoding is named, not guessed, and the BOM is remembered for the save.
    if let Some((bom, bom_len)) = bom_of(bytes) {
        let encoding = bom.encoding();
        let decoder = encoding.encoding();
        let (decoded, had_errors) = decoder.decode_without_bom_handling(&bytes[bom_len..]);
        let (text, eol) = EolMap::scan(&decoded);
        return Ok(Detected {
            text,
            eol,
            encoding,
            bom: Some(bom),
            lossy: had_errors,
        });
    }

    // 2. Binary / BOM-less UTF-16 sniff, **before** UTF-8 validation — a NUL byte is a valid UTF-8
    //    scalar, so "valid UTF-8" cannot be the first filter for a *text* route. This is the same
    //    rule step 5's `FsCaps.binary_sniff_bytes` enforces, so the two cannot disagree.
    if bomless_utf16_lane(bytes).is_some() {
        return Err(DocumentError::Utf16WithoutBom);
    }
    if bytes[..bytes.len().min(UTF16_SNIFF_BYTES)].contains(&0) {
        return Err(DocumentError::Binary);
    }

    // 3. Valid UTF-8 is the fast path, and must not consult the detector.
    if let Ok(text) = std::str::from_utf8(bytes) {
        let (normalized, eol) = EolMap::scan(text);
        return Ok(Detected {
            text: normalized,
            eol,
            encoding: EncodingKind::Utf8,
            bom: None,
            lossy: false,
        });
    }

    // 4. Legacy detection: a file, not email; UTF-8 detection allowed because step 3 proved the
    //    bytes are not UTF-8.
    let mut detector = EncodingDetector::new(Iso2022JpDetection::Deny);
    detector.feed(bytes, true);
    let guessed = detector.guess(None, Utf8Detection::Allow);
    if guessed == UTF_16LE || guessed == UTF_16BE || guessed == encoding_rs::REPLACEMENT {
        return Err(DocumentError::UnsupportedEncoding {
            label: guessed.name().to_string(),
        });
    }
    let encoding = match guessed.name() {
        "UTF-8" => EncodingKind::Utf8,
        name => EncodingKind::Legacy {
            label: static_name(name),
        },
    };

    // 5. Decode with the chosen encoding; malformed bytes become U+FFFD and mark the buffer lossy.
    let (decoded, had_errors) = guessed.decode_without_bom_handling(bytes);
    let (text, eol) = EolMap::scan(&decoded);
    Ok(Detected {
        text,
        eol,
        encoding,
        bom: None,
        lossy: had_errors,
    })
}

/// `encoding_rs` returns `&'static str` names, so re-interning a name it just produced is a lookup,
/// not an allocation; unknown names cannot occur but fall back to the UTF-8 name rather than panic.
fn static_name(name: &str) -> &'static str {
    Encoding::for_label(name.as_bytes()).map_or("utf-8", Encoding::name)
}

/// The NUL-lane heuristic that recognises BOM-less UTF-16 without guessing which endianness.
fn bomless_utf16_lane(bytes: &[u8]) -> Option<u8> {
    let sample = &bytes[..bytes.len().min(UTF16_SNIFF_BYTES)];
    if sample.len() < 8 {
        return None;
    }
    let mut even_nul = 0_usize;
    let mut odd_nul = 0_usize;
    let mut even = 0_usize;
    let mut odd = 0_usize;
    for (index, byte) in sample.iter().enumerate() {
        let is_nul = *byte == 0;
        if index % 2 == 0 {
            even += 1;
            even_nul += usize::from(is_nul);
        } else {
            odd += 1;
            odd_nul += usize::from(is_nul);
        }
    }
    let even_ratio = even_nul as f32 / even.max(1) as f32;
    let odd_ratio = odd_nul as f32 / odd.max(1) as f32;
    // One lane is mostly NUL and the other mostly not: UTF-16 text, not binary with NULs.
    if even_ratio >= NUL_LANE_THRESHOLD && odd_ratio < NUL_LANE_THRESHOLD {
        Some(0)
    } else if odd_ratio >= NUL_LANE_THRESHOLD && even_ratio < NUL_LANE_THRESHOLD {
        Some(1)
    } else {
        None
    }
}

/// Encode a normalized text back to file bytes, preserving the EOL map, encoding and BOM.
///
/// The encoded bytes are **verified** by decoding them again and comparing to `text`; a mismatch or
/// an unmappable character is an error, never a write.
pub fn encode(
    text: &str,
    eol: &EolMap,
    encoding: EncodingKind,
    bom: Option<Bom>,
) -> Result<Vec<u8>, DocumentError> {
    if let Some(bom) = bom
        && bom.encoding() != encoding
    {
        return Err(DocumentError::Internal {
            message: format!(
                "the BOM {:?} does not match the encoding {:?}",
                bom, encoding
            ),
        });
    }
    let with_bom = |body: Vec<u8>| -> Vec<u8> {
        match bom {
            Some(bom) => {
                let mut out = Vec::with_capacity(bom.bytes().len() + body.len());
                out.extend_from_slice(bom.bytes());
                out.extend_from_slice(&body);
                out
            }
            None => body,
        }
    };

    let raw = eol.apply(text)?;
    let bytes = match encoding {
        EncodingKind::Utf8 => with_bom(raw.into_bytes()),
        EncodingKind::Utf16Le | EncodingKind::Utf16Be => {
            let units: Vec<u16> = raw.encode_utf16().collect();
            let mut body = Vec::with_capacity(units.len() * 2);
            for unit in units {
                let pair = match encoding {
                    EncodingKind::Utf16Le => unit.to_le_bytes(),
                    EncodingKind::Utf16Be => unit.to_be_bytes(),
                    _ => unreachable!("matched above"),
                };
                body.extend_from_slice(&pair);
            }
            with_bom(body)
        }
        EncodingKind::Legacy { label } => {
            let decoder = encoding.encoding();
            let (body, _actual, had_unmappable) = decoder.encode(&raw);
            if had_unmappable && let Some((offset, character)) = first_unmappable(&raw, decoder) {
                return Err(DocumentError::Unmappable {
                    encoding: label,
                    offset,
                    character,
                });
            }
            body.into_owned()
        }
    };

    verify_round_trip(text, &bytes, encoding, bom)?;
    Ok(bytes)
}

/// Find the first character a legacy encoder cannot represent, with its byte offset.
fn first_unmappable(raw: &str, decoder: &'static Encoding) -> Option<(u32, char)> {
    for (offset, character) in raw.char_indices() {
        let single = character.to_string();
        let (_, _, unmappable) = decoder.encode(&single);
        if unmappable {
            return Some((u32::try_from(offset).unwrap_or(u32::MAX), character));
        }
    }
    None
}

/// Re-decode the encoded bytes and compare the text. This is the save-path guard against silent
/// replacement (research E58).
fn verify_round_trip(
    expected: &str,
    bytes: &[u8],
    encoding: EncodingKind,
    bom: Option<Bom>,
) -> Result<(), DocumentError> {
    let bom_len = bom.map_or(0, |bom| bom.bytes().len());
    let body = bytes.get(bom_len..).unwrap_or_default();
    let decoded = match encoding {
        EncodingKind::Utf8 => {
            std::str::from_utf8(body).map_err(|error| DocumentError::RoundTripMismatch {
                encoding: encoding.label(),
                offset: u32::try_from(error.valid_up_to()).unwrap_or(u32::MAX),
            })?
        }
        EncodingKind::Utf16Le | EncodingKind::Utf16Be => {
            // Hand-decode the UTF-16 body back into text; a lone surrogate is a mismatch.
            let units: Vec<u16> = body
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| match encoding {
                    EncodingKind::Utf16Le => u16::from_le_bytes(*pair),
                    EncodingKind::Utf16Be => u16::from_be_bytes(*pair),
                    _ => unreachable!("matched above"),
                })
                .collect();
            let text =
                String::from_utf16(&units).map_err(|_| DocumentError::RoundTripMismatch {
                    encoding: encoding.label(),
                    offset: 0,
                })?;
            return compare_normalized(expected, &text, encoding);
        }
        EncodingKind::Legacy { .. } => {
            let (decoded, had_errors) = encoding.encoding().decode_without_bom_handling(body);
            if had_errors {
                return Err(DocumentError::RoundTripMismatch {
                    encoding: encoding.label(),
                    offset: 0,
                });
            }
            return compare_normalized(expected, &decoded, encoding);
        }
    };
    compare_normalized(expected, decoded, encoding)
}

/// Compare the normalized forms (the EOL map has already been re-applied to the encoded bytes).
fn compare_normalized(
    expected: &str,
    decoded: &str,
    encoding: EncodingKind,
) -> Result<(), DocumentError> {
    let (normalized, _) = EolMap::scan(decoded);
    if normalized == expected {
        return Ok(());
    }
    let offset = normalized
        .bytes()
        .zip(expected.bytes())
        .position(|(left, right)| left != right)
        .unwrap_or_else(|| normalized.len().min(expected.len()));
    Err(DocumentError::RoundTripMismatch {
        encoding: encoding.label(),
        offset: u32::try_from(offset).unwrap_or(u32::MAX),
    })
}

#[cfg(test)]
mod tests {
    use super::{Bom, EncodingKind, bom_of, detect, encode};
    use crate::eol::EolMap;
    use crate::error::DocumentError;

    /// A small corpus of decoded documents: (text, normalized, eol wire).
    fn corpora() -> Vec<(&'static str, &'static str)> {
        vec![
            ("ascii", "fn main() {}\n"),
            (
                "cjk",
                "\u{3053}\u{3093}\u{306b}\u{3061}\u{306f}\n\u{4e16}\u{754c}\n",
            ),
            ("emoji", "a\u{1f600}b\n\u{1f1ef}\u{1f1f5}\n"),
            ("mixed", "a\r\nb\nc\rd"),
            ("no-newline", "last line"),
        ]
    }

    #[test]
    fn utf8_round_trips_byte_identically() {
        for (name, original) in corpora() {
            let detected = detect(original.as_bytes()).expect("detect");
            assert!(!detected.lossy, "{name}");
            assert_eq!(detected.encoding, EncodingKind::Utf8, "{name}");
            assert_eq!(detected.bom, None, "{name}");
            let bytes = encode(
                &detected.text,
                &detected.eol,
                detected.encoding,
                detected.bom,
            )
            .expect("encode");
            assert_eq!(bytes, original.as_bytes(), "{name}");
        }
    }

    #[test]
    fn utf8_bom_is_kept_and_re_emitted() {
        let original = "\u{feff}hello\n";
        let bytes = original.as_bytes();
        assert_eq!(bom_of(bytes), Some((Bom::Utf8, 3)));
        let detected = detect(bytes).expect("detect");
        assert_eq!(detected.bom, Some(Bom::Utf8));
        assert_eq!(detected.text, "hello\n");
        let out = encode(
            &detected.text,
            &detected.eol,
            detected.encoding,
            detected.bom,
        )
        .expect("encode");
        assert_eq!(out, bytes);
    }

    #[test]
    fn utf16_le_and_be_round_trip_with_the_bom() {
        for (encoding, bom, make) in [
            (
                EncodingKind::Utf16Le,
                Bom::Utf16Le,
                (|units: &[u16]| {
                    units
                        .iter()
                        .flat_map(|u| u.to_le_bytes())
                        .collect::<Vec<u8>>()
                }) as fn(&[u16]) -> Vec<u8>,
            ),
            (
                EncodingKind::Utf16Be,
                Bom::Utf16Be,
                (|units: &[u16]| {
                    units
                        .iter()
                        .flat_map(|u| u.to_be_bytes())
                        .collect::<Vec<u8>>()
                }) as fn(&[u16]) -> Vec<u8>,
            ),
        ] {
            let original = "\u{3053}\u{3093}\u{306b}\u{3061}\u{306f}\r\n\u{1f600}\n".to_string();
            let units: Vec<u16> = original.encode_utf16().collect();
            let mut bytes = bom.bytes().to_vec();
            bytes.extend_from_slice(&make(&units));
            let detected = detect(&bytes).expect("detect");
            assert_eq!(detected.encoding, encoding);
            assert_eq!(detected.bom, Some(bom));
            assert_eq!(
                detected.text,
                "\u{3053}\u{3093}\u{306b}\u{3061}\u{306f}\n\u{1f600}\n"
            );
            let out = encode(
                &detected.text,
                &detected.eol,
                detected.encoding,
                detected.bom,
            )
            .expect("encode");
            assert_eq!(out, bytes);
        }
    }

    #[test]
    fn legacy_lossless_text_is_writable_in_its_own_encoding() {
        // Windows-1252: "café\r\n" (0xE9), detected as windows-1252 by chardetng.
        let mut bytes = b"caf".to_vec();
        bytes.push(0xE9);
        bytes.extend_from_slice(b"\r\n");
        let detected = detect(&bytes).expect("detect");
        assert!(!detected.lossy);
        assert_eq!(detected.encoding.label(), "windows-1252");
        let out = encode(
            &detected.text,
            &detected.eol,
            detected.encoding,
            detected.bom,
        )
        .expect("encode");
        assert_eq!(out, bytes);
    }

    #[test]
    fn an_unmappable_character_is_refused_not_replaced() {
        let detected = detect(b"caf\xE9\r\n").expect("detect");
        assert_eq!(detected.encoding.label(), "windows-1252");
        // A snowman has no windows-1252 representation; the save must refuse, never write `&#9731;`.
        let error = encode(
            "caf\u{00e9}\u{2603}\r\n",
            &detected.eol,
            detected.encoding,
            detected.bom,
        )
        .expect_err("unmappable");
        assert!(
            matches!(error, DocumentError::Unmappable { .. }),
            "{error:?}"
        );
        assert_eq!(error.wire_code(), "file_encoding_unmappable");
    }

    #[test]
    fn malformed_utf16_is_lossy_and_therefore_read_only() {
        // UTF-16LE with an unpaired high surrogate: the decoder replaces it, so the buffer is lossy.
        let mut bytes = Bom::Utf16Le.bytes().to_vec();
        bytes.extend_from_slice(&[0x00, 0xD8, b'o', 0x00, b'k', 0x00]);
        let detected = detect(&bytes).expect("detect");
        assert!(detected.lossy);
        assert!(detected.text.contains('\u{fffd}'));
    }

    #[test]
    fn bomless_utf16_is_refused_with_a_hint() {
        let units: Vec<u16> = "hello world".encode_utf16().collect();
        let mut bytes = Vec::new();
        for unit in units {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        let error = detect(&bytes).expect_err("refused");
        assert_eq!(error, DocumentError::Utf16WithoutBom);
        assert_eq!(error.wire_code(), "file_encoding_unsupported");
    }

    #[test]
    fn binary_is_refused() {
        let error = detect(b"PNG\0\0\0\x01").expect_err("binary");
        assert_eq!(error, DocumentError::Binary);
    }

    #[test]
    fn labels_are_whatwg_and_fail_closed() {
        assert_eq!(EncodingKind::Utf8.label(), "utf-8");
        assert_eq!(EncodingKind::parse("utf8"), Some(EncodingKind::Utf8));
        assert_eq!(EncodingKind::parse("UTF-8"), Some(EncodingKind::Utf8));
        assert_eq!(
            EncodingKind::parse("latin1").map(EncodingKind::label),
            Some("windows-1252")
        );
        assert_eq!(EncodingKind::parse("not-an-encoding"), None);
        assert_eq!(Bom::parse("utf-16be"), Some(Bom::Utf16Be));
        assert_eq!(Bom::parse("utf-32"), None);
    }

    #[test]
    fn a_bom_that_disagrees_with_the_encoding_is_an_error() {
        let (text, eol) = EolMap::scan("hello");
        let error = encode(&text, &eol, EncodingKind::Utf8, Some(Bom::Utf16Le))
            .expect_err("mismatched bom");
        assert!(matches!(error, DocumentError::Internal { .. }));
    }
}
