//! File URIs: the third wire form of a path, used by links, drag-and-drop and the webview.
//!
//! Rendering follows RFC 8089: `file:///C:/Users/dev`, `file://server/share/x`,
//! `file:///home/dev`. Parsing percent-decodes **per segment**; an encoded separator (`%2F`,
//! `%5C`) is refused rather than becoming a path boundary, because that is how a URI turns
//! into a traversal. `file://localhost/...` is treated as the local machine, per the RFC.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::AbsolutePath;
use super::PathError;
use super::style::PathStyle;

/// A `file:` URI, wrapping the path it names.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FileUri {
    path: AbsolutePath,
}

impl FileUri {
    /// Wrap an absolute path as a file URI.
    #[must_use]
    pub fn new(path: AbsolutePath) -> Self {
        Self { path }
    }

    /// The path the URI names.
    #[must_use]
    pub fn path(&self) -> &AbsolutePath {
        &self.path
    }

    /// Consume the URI and return the path.
    #[must_use]
    pub fn into_path(self) -> AbsolutePath {
        self.path
    }

    /// Parse a `file:` URI.
    pub fn parse(text: &str) -> Result<Self, PathError> {
        if text.contains('\0') {
            return Err(PathError::Nul);
        }
        let Some((scheme, rest)) = text.split_once(':') else {
            return Err(PathError::NotFileUri);
        };
        if !scheme.eq_ignore_ascii_case("file") {
            return Err(PathError::NotFileUri);
        }

        if let Some(after_authority_slashes) = rest.strip_prefix("//") {
            if after_authority_slashes.starts_with('/') {
                // `file:///…`: empty authority, local path.
                let decoded = decode_path(after_authority_slashes)?;
                return Self::from_local_path(&decoded);
            }
            let Some(slash) = after_authority_slashes.find('/') else {
                return Err(PathError::InvalidUri {
                    what: "a file URI with an authority must also name a path",
                });
            };
            let authority = &after_authority_slashes[..slash];
            let encoded_path = &after_authority_slashes[slash..];
            if authority.eq_ignore_ascii_case("localhost") {
                let decoded = decode_path(encoded_path)?;
                return Self::from_local_path(&decoded);
            }
            if authority.contains('%') {
                return Err(PathError::InvalidPercentEncoding);
            }
            return Self::from_unc(authority, encoded_path);
        }
        if rest.starts_with('/') {
            // `file:/…` is a legal spelling of a local file URI.
            let decoded = decode_path(rest)?;
            return Self::from_local_path(&decoded);
        }
        Err(PathError::InvalidUri {
            what: "expected `file:///absolute/path`",
        })
    }

    fn from_local_path(decoded: &str) -> Result<Self, PathError> {
        debug_assert!(decoded.starts_with('/'));
        let without_leading = decoded.trim_start_matches('/');
        let bytes = without_leading.as_bytes();
        let drive_prefixed = bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
        let path = if drive_prefixed {
            AbsolutePath::parse_with_style(without_leading, PathStyle::Windows)?
        } else {
            AbsolutePath::parse_with_style(decoded, PathStyle::Posix)?
        };
        Ok(Self { path })
    }

    fn from_unc(authority: &str, encoded_path: &str) -> Result<Self, PathError> {
        let parts: Vec<&str> = encoded_path
            .split('/')
            .filter(|part| !part.is_empty())
            .collect();
        let Some(share) = parts.first() else {
            return Err(PathError::UncIncomplete);
        };
        let mut canonical = format!("//{authority}/{share}");
        for part in &parts[1..] {
            canonical.push('/');
            canonical.push_str(&decode_segment(part)?);
        }
        let path = AbsolutePath::parse_with_style(&canonical, PathStyle::Windows)?;
        Ok(Self { path })
    }

    /// Render the URI (allocating; the URI is a derived form, not the stored representation).
    #[must_use]
    pub fn to_uri_string(&self) -> String {
        render_uri(&self.path)
    }
}

impl AbsolutePath {
    /// This path as a `file:` URI.
    #[must_use]
    pub fn to_file_uri(&self) -> FileUri {
        FileUri::new(self.clone())
    }

    /// Parse a `file:` URI into an absolute path.
    pub fn from_file_uri(text: &str) -> Result<Self, PathError> {
        FileUri::parse(text).map(FileUri::into_path)
    }
}

fn render_uri(path: &AbsolutePath) -> String {
    let canonical = path.as_str();
    if let Some(body) = canonical.strip_prefix("//") {
        let mut parts = body.splitn(3, '/');
        let server = parts.next().unwrap_or_default();
        let share = parts.next().unwrap_or_default();
        let mut rendered = format!(
            "file://{}/{}",
            encode_segment(server),
            encode_segment(share)
        );
        if let Some(rest) = parts.next()
            && !rest.is_empty()
        {
            rendered.push('/');
            rendered.push_str(&encode_path(rest));
        }
        return rendered;
    }
    if path.style().is_windows() {
        format!("file:///{}", encode_path(canonical))
    } else {
        format!("file://{}", encode_path(canonical))
    }
}

fn encode_path(text: &str) -> String {
    text.split('/')
        .map(encode_segment)
        .collect::<Vec<_>>()
        .join("/")
}

fn encode_segment(segment: &str) -> String {
    let mut encoded = String::with_capacity(segment.len());
    for byte in segment.bytes() {
        let unescaped = byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'-' | b'.' | b'_' | b'~' | b':' | b'@' | b'+' | b',' | b';' | b'='
            );
        if unescaped {
            encoded.push(char::from(byte));
        } else {
            encoded.push('%');
            encoded.push(hex_digit(byte >> 4));
            encoded.push(hex_digit(byte & 0x0f));
        }
    }
    encoded
}

fn hex_digit(value: u8) -> char {
    match value {
        0..=9 => char::from(b'0' + value),
        _ => char::from(b'A' + (value - 10)),
    }
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn decode_path(encoded: &str) -> Result<String, PathError> {
    let decoded: Result<Vec<String>, PathError> = encoded.split('/').map(decode_segment).collect();
    Ok(decoded?.join("/"))
}

fn decode_segment(segment: &str) -> Result<String, PathError> {
    let bytes = segment.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let Some(high) = bytes.get(index + 1).copied().and_then(hex_value) else {
                return Err(PathError::InvalidPercentEncoding);
            };
            let Some(low) = bytes.get(index + 2).copied().and_then(hex_value) else {
                return Err(PathError::InvalidPercentEncoding);
            };
            let decoded = (high << 4) | low;
            if decoded == 0 {
                return Err(PathError::Nul);
            }
            if decoded == b'/' || decoded == b'\\' {
                return Err(PathError::Unsupported {
                    what: "a file URI must not percent-encode a path separator",
                });
            }
            out.push(decoded);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).map_err(|_| PathError::InvalidUri {
        what: "percent-decoded path is not valid UTF-8",
    })
}

impl fmt::Display for FileUri {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.to_uri_string())
    }
}

impl FromStr for FileUri {
    type Err = PathError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value)
    }
}

impl TryFrom<&str> for FileUri {
    type Error = PathError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Self::parse(value)
    }
}

impl From<AbsolutePath> for FileUri {
    fn from(path: AbsolutePath) -> Self {
        Self::new(path)
    }
}

impl Serialize for FileUri {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_uri_string())
    }
}

impl<'de> Deserialize<'de> for FileUri {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = <String as Deserialize>::deserialize(deserializer)?;
        Self::parse(&raw).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::FileUri;
    use crate::path::{AbsolutePath, PathError};

    fn round_trip(path: &str) -> (String, String) {
        let absolute = AbsolutePath::parse(path).expect("path");
        let uri = absolute.to_file_uri();
        let rendered = uri.to_uri_string();
        let parsed = FileUri::parse(&rendered).expect("uri");
        assert_eq!(parsed.path(), &absolute, "{path} -> {rendered}");
        (rendered.clone(), parsed.path().as_str().to_string())
    }

    #[test]
    fn windows_drive_uri_round_trips() {
        let (uri, canonical) = round_trip(r"C:\Users\Dev\project");
        assert_eq!(uri, "file:///C:/Users/Dev/project");
        assert_eq!(canonical, "C:/Users/Dev/project");
    }

    #[test]
    fn unc_uri_round_trips() {
        let (uri, canonical) = round_trip(r"\\server\share\dir\file.txt");
        assert_eq!(uri, "file://server/share/dir/file.txt");
        assert_eq!(canonical, "//server/share/dir/file.txt");
    }

    #[test]
    fn posix_uri_round_trips() {
        let (uri, canonical) = round_trip("/home/dev/project");
        assert_eq!(uri, "file:///home/dev/project");
        assert_eq!(canonical, "/home/dev/project");
    }

    #[test]
    fn spaces_and_non_ascii_are_percent_encoded() {
        let absolute = AbsolutePath::parse(r"C:\Users\Dev\my project\café").expect("path");
        let uri = absolute.to_file_uri().to_uri_string();
        assert_eq!(uri, "file:///C:/Users/Dev/my%20project/caf%C3%A9");
        let parsed = FileUri::parse(&uri).expect("uri");
        assert_eq!(parsed.path(), &absolute);
    }

    #[test]
    fn localhost_authority_is_local() {
        let parsed = FileUri::parse("file://localhost/C:/Users/Dev").expect("uri");
        assert_eq!(parsed.path().as_str(), "C:/Users/Dev");
        let parsed = FileUri::parse("file://localhost/home/dev").expect("uri");
        assert_eq!(parsed.path().as_str(), "/home/dev");
    }

    #[test]
    fn single_slash_form_is_accepted() {
        let parsed = FileUri::parse("file:/home/dev").expect("uri");
        assert_eq!(parsed.path().as_str(), "/home/dev");
    }

    #[test]
    fn non_file_schemes_and_malformed_uris_are_refused() {
        for text in [
            "http://example.com/x",
            "file:relative/path",
            "file://",
            "file://server",
            "not a uri",
        ] {
            assert!(FileUri::parse(text).is_err(), "{text:?} must be refused");
        }
    }

    #[test]
    fn encoded_separators_and_nul_are_refused() {
        assert!(matches!(
            FileUri::parse("file:///home/dev/a%2Fb"),
            Err(PathError::Unsupported { .. })
        ));
        assert!(matches!(
            FileUri::parse("file:///home/dev/a%5Cb"),
            Err(PathError::Unsupported { .. })
        ));
        assert!(matches!(
            FileUri::parse("file:///home/dev/a%00b"),
            Err(PathError::Nul)
        ));
        assert!(matches!(
            FileUri::parse("file:///home/dev/a%zzb"),
            Err(PathError::InvalidPercentEncoding)
        ));
    }

    #[test]
    fn serde_is_the_uri_string() {
        let path = AbsolutePath::parse(r"C:\Users\Dev").expect("path");
        let json = serde_json::to_string(&path.to_file_uri()).expect("serialise");
        assert_eq!(json, "\"file:///C:/Users/Dev\"");
        let parsed: FileUri = serde_json::from_str(&json).expect("deserialise");
        assert_eq!(parsed.path(), &path);
    }

    #[test]
    fn converting_between_path_and_uri_is_symmetric() {
        let path = AbsolutePath::parse("/srv/proj").expect("path");
        let uri = FileUri::from(path.clone());
        assert_eq!(uri.clone().into_path(), path);
        assert_eq!(
            AbsolutePath::from_file_uri(&uri.to_uri_string()).expect("path"),
            path
        );
    }
}
