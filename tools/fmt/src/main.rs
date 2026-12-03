//! fmtmcp — MCP 2.0, compiled format tools over stdio.
//!
//! CLI: `fmtmcp --read-root DIR [--read-root DIR]... [--write-root DIR]...`
//! At least one read root is required; without a write root the server can still detect, inspect
//! and extract text, but `fmt_convert` refuses to write.
//!
//! The protocol machinery is `craft-mcp-server` (vendored scrap): this binary only implements
//! [`craft_mcp_server::Tools`] and the five tools. Every tool failure is a tool result with
//! `isError: true`, never a panic and never a JSON-RPC error, so a hostile file cannot take the
//! server down.
//!
//! The server is **dual-era**: a legacy client uses the `initialize` handshake (`2025-06-18` and
//! earlier), and a `2026-07-28` client is served statelessly from per-request
//! `params._meta` (`server/discover`, `resultType`, `ttlMs`/`cacheScope`). Both eras expose the
//! same five tools with the same payloads; only the protocol wrappers differ.

mod caps;
mod convert;
mod detect;
mod drop;
mod extract;
mod inspect;
mod roots;

use std::io;
use std::path::PathBuf;
use std::process::ExitCode;

use craft_mcp_server::{Effect, Info, Options, Server, Tools, object, string, text_result, tool};
use serde_json::{Value, json};

use roots::Roots;

const NAME: &str = "fmtmcp";
const TITLE: &str = "Format-aware MCP 2.0 (compiled parsers)";
const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Longest request line accepted; matches the `Info.max_line` the server enforces.
const MAX_LINE: usize = 1 << 20;
/// Largest file any tool reads into memory.
const MAX_FILE_BYTES: u64 = 256 << 20;
/// Leading bytes handed to signature detection.
const HEAD_BYTES: usize = 65536;
const DEFAULT_MAX_CHARS: u64 = 20_000;
const MAX_MAX_CHARS: u64 = 1_000_000;

const USAGE: &str = "\
fmtmcp — format-aware MCP 2.0 server (stdio JSON-RPC)

usage:
  fmtmcp --read-root DIR [--read-root DIR]... [--write-root DIR]...

  --read-root DIR    directory a tool `path` may resolve inside (repeatable, at least one)
  --write-root DIR   directory fmt_convert's `out` may resolve inside (repeatable)
  --help, -h         print this help
  --version, -V      print the version

protocol: dual-era. Legacy: initialize, tools/list, tools/call, resources/*, prompts/*, ping,
notifications/initialized. Modern (2026-07-28): per-request params._meta, server/discover,
tools/list, tools/call, resources/*, prompts/* with resultType complete and cache hints; ping
and logging/setLevel are refused. Tasks and subscriptions/listen are refused in both eras.
Only JSON-RPC messages go to stdout; diagnostics go to stderr.
";

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(code) => code,
    }
}

fn run() -> Result<(), ExitCode> {
    let mut read_roots: Vec<PathBuf> = Vec::new();
    let mut write_roots: Vec<PathBuf> = Vec::new();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--read-root" => {
                index += 1;
                let Some(dir) = args.get(index) else {
                    return Err(usage_failure("--read-root needs a directory"));
                };
                read_roots.push(canonical_root(dir)?);
            }
            "--write-root" => {
                index += 1;
                let Some(dir) = args.get(index) else {
                    return Err(usage_failure("--write-root needs a directory"));
                };
                write_roots.push(canonical_root(dir)?);
            }
            "--help" | "-h" => {
                print!("{USAGE}");
                return Ok(());
            }
            "--version" | "-V" => {
                println!("{NAME} {VERSION}");
                return Ok(());
            }
            other => return Err(usage_failure(&format!("unknown argument `{other}`"))),
        }
        index += 1;
    }
    if read_roots.is_empty() {
        return Err(usage_failure(
            "at least one --read-root is required (refusing to run without a root)",
        ));
    }

    let tools = FmtTools {
        roots: Roots {
            read: read_roots,
            write: write_roots,
        },
    };
    let mut server = Server::new(
        Info {
            name: NAME,
            title: TITLE,
            version: VERSION,
            max_line: MAX_LINE,
        },
        tools,
    )
    .with_options(Options {
        tool_errors_as_results: true,
        ..Options::default()
    });

    let stdin = io::stdin();
    let stdout = io::stdout();
    if let Err(e) = server.serve(stdin.lock(), stdout.lock()) {
        eprintln!("{NAME}: stdio server stopped: {e}");
        return Err(ExitCode::FAILURE);
    }
    Ok(())
}

fn canonical_root(dir: &str) -> Result<PathBuf, ExitCode> {
    match std::fs::canonicalize(dir) {
        Ok(path) if path.is_dir() => Ok(path),
        Ok(path) => Err(usage_failure(&format!(
            "--root `{}` is not a directory",
            path.display()
        ))),
        Err(e) => Err(usage_failure(&format!(
            "--root `{dir}` cannot be resolved: {e}"
        ))),
    }
}

fn usage_failure(message: &str) -> ExitCode {
    eprintln!("{NAME}: {message}\n\n{USAGE}");
    ExitCode::from(2)
}

// ---------------------------------------------------------------- tools

struct FmtTools {
    roots: Roots,
}

impl Tools for FmtTools {
    fn instructions(&self) -> String {
        let read = self
            .roots
            .read
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(", ");
        let write = if self.roots.write.is_empty() {
            "none declared (conversion is refused)".to_string()
        } else {
            self.roots
                .write
                .iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        };
        format!(
            "fmtmcp {VERSION} inspects and converts files with compiled Rust parsers. \
             Protocol: dual-era — 2025-era clients use initialize; 2026-07-28 clients send \
             io.modelcontextprotocol/protocolVersion and io.modelcontextprotocol/clientCapabilities \
             in every request's _meta (there is no handshake, every result carries resultType, and \
             lists/reads also carry ttlMs/cacheScope) and may call server/discover first. \
             Read roots: {read}. Write roots: {write}. \
             Paths are resolved inside those roots only; `..`, absolute spellings and symlinks may not leave them. \
             Tools: fmt_detect (bytes-first format identification with evidence and confidence), \
             fmt_inspect (per-family JSON summary: image, PSD, DOCX, XLSX, ZIP, PDF, Markdown, HTML, text), \
             fmt_extract_text (plain text for DOCX, Markdown, HTML and text; PDF text is not supported), \
             fmt_convert (raster re-encode; DOCX/Markdown/HTML to md/txt/html where a writer exists, with a \
             `dropped` count and `report` sentence for every construct the target cannot carry), \
             fmt_capabilities (exactly what this binary supports and does not). \
             Failures are `isError` results with a reason; no OCR, no rendering, no network."
        )
    }

    fn list(&mut self) -> Vec<Value> {
        vec![
            tool(
                "fmt_detect",
                "Detect format",
                "Identify a file's format from its leading bytes and its extension. Reports which evidence decided \
                 it (bytes signature, ZIP container refined by extension, or extension only), the confidence, and \
                 whether the extension disagrees with the bytes. Also says which operations this server has for \
                 the detected family.",
                object(
                    json!({"path": string("File path, relative to or inside a --read-root")}),
                    &["path"],
                ),
                Effect::ReadOnly,
            ),
            tool(
                "fmt_inspect",
                "Inspect file",
                "A JSON summary by format family, only from facts the adopted parsers expose: image dimensions/\
                 channels/bit depth; PSD canvas, layer count and image data types; DOCX paragraph/table/heading \
                 counts, the construct counts a conversion would report (notes, comments, revisions, text boxes, \
                 images, sections, fields, headers, footers) and core properties; XLSX sheet names, rows and \
                 columns; ZIP entry count and names; PDF page count, version and encryption; Markdown/HTML \
                 document structure; text statistics.",
                object(
                    json!({"path": string("File path, relative to or inside a --read-root")}),
                    &["path"],
                ),
                Effect::ReadOnly,
            ),
            tool(
                "fmt_extract_text",
                "Extract plain text",
                "Plain text for DOCX (body story), Markdown, HTML and plain-text files. PDF text extraction is not \
                 implemented and returns an explanation rather than a guess. Truncated output says so at the end.",
                object(
                    json!({
                        "path": string("File path, relative to or inside a --read-root"),
                        "max_chars": {
                            "type": "integer",
                            "minimum": 1,
                            "maximum": MAX_MAX_CHARS,
                            "description": "Most characters to return (default 20000)"
                        }
                    }),
                    &["path"],
                ),
                Effect::ReadOnly,
            ),
            tool(
                "fmt_convert",
                "Convert file",
                "Convert to a format this build actually writes: raster images re-encode to png/jpg/webp/bmp and \
                 the other writable codec formats; DOCX to md/txt/html; Markdown to md/txt/html; HTML to txt/md; \
                 text to txt. Unsupported pairs are refused with the supported list. `out` must resolve inside a \
                 --write-root. Word-model conversions report what the target could not carry: `dropped` (counts of \
                 notes, comments, revisions, text boxes, images, sections, fields, headers and footers) and a \
                 `report` sentence built from the same model, so the output never pretends to be complete.",
                object(
                    json!({
                        "path": string("Source file path, relative to or inside a --read-root"),
                        "out": string("Destination path (its extension names the target format), inside a --write-root")
                    }),
                    &["path", "out"],
                ),
                Effect::Files,
            ),
            tool(
                "fmt_capabilities",
                "List capabilities",
                "The formats and operations this binary actually supports, with its honest limits (no OCR, no \
                 rendering, no network, PDF text unsupported, conversion pairs listed). Static.",
                object(json!({}), &[]),
                Effect::ReadOnly,
            ),
        ]
    }

    fn call(&mut self, name: &str, args: &Value) -> Value {
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            run_tool(&self.roots, name, args)
        }));
        match outcome {
            Ok(Ok(result)) => result,
            Ok(Err(message)) => text_result(format!("{name}: {message}"), true),
            Err(payload) => text_result(
                format!(
                    "{name}: internal error while parsing a hostile file (panic caught): {}",
                    panic_text(&*payload)
                ),
                true,
            ),
        }
    }
}

fn panic_text(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_string()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "no message".into()
    }
}

// ---------------------------------------------------------------- tool implementations

fn run_tool(roots: &Roots, name: &str, args: &Value) -> Result<Value, String> {
    match name {
        "fmt_detect" => tool_detect(roots, args),
        "fmt_inspect" => tool_inspect(roots, args),
        "fmt_extract_text" => tool_extract_text(roots, args),
        "fmt_convert" => tool_convert(roots, args),
        "fmt_capabilities" => Ok(text_result(caps::capabilities().to_string(), false)),
        other => Err(format!("unknown tool `{other}`")),
    }
}

fn argument<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("missing string argument `{key}`"))
}

fn file_name_of(path: &std::path::Path, given: &str) -> String {
    path.file_name().map_or_else(
        || given.to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

fn tool_detect(roots: &Roots, args: &Value) -> Result<Value, String> {
    let given = argument(args, "path")?;
    let path = roots.resolve_read(given)?;
    let head = roots::read_head(&path, HEAD_BYTES)?;
    let detection = detect::detect(&file_name_of(&path, given), &head);
    let bytes = std::fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0);
    let mut value = detection.json();
    value["path"] = json!(given);
    value["bytes"] = json!(bytes);
    value["server_support"] = json!({
        "inspect": detect::inspect_supported(detection.family),
        "extract_text": detect::extract_supported(detection.family),
        "convert": matches!(
            detection.family,
            detect::Family::Image
                | detect::Family::Docx
                | detect::Family::Markdown
                | detect::Family::Html
                | detect::Family::Text
        ),
    });
    Ok(text_result(value.to_string(), false))
}

fn tool_inspect(roots: &Roots, args: &Value) -> Result<Value, String> {
    let given = argument(args, "path")?;
    let path = roots.resolve_read(given)?;
    let bytes = roots::read_file(&path, MAX_FILE_BYTES)?;
    let head = &bytes[..bytes.len().min(HEAD_BYTES)];
    let detection = detect::detect(&file_name_of(&path, given), head);
    let mut value = inspect::inspect(&detection, &bytes)?;
    value["path"] = json!(given);
    Ok(text_result(value.to_string(), false))
}

fn tool_extract_text(roots: &Roots, args: &Value) -> Result<Value, String> {
    let given = argument(args, "path")?;
    let path = roots.resolve_read(given)?;
    let bytes = roots::read_file(&path, MAX_FILE_BYTES)?;
    let head = &bytes[..bytes.len().min(HEAD_BYTES)];
    let detection = detect::detect(&file_name_of(&path, given), head);
    let max_chars = args
        .get("max_chars")
        .and_then(Value::as_u64)
        .unwrap_or(DEFAULT_MAX_CHARS)
        .clamp(1, MAX_MAX_CHARS) as usize;
    let text = extract::extract(detection.family, &bytes)?;
    let (mut text, truncated) = extract::truncate_chars(&text, max_chars);
    if truncated {
        text.push_str(&format!(
            "\n\n[fmtmcp: output truncated at {max_chars} characters; pass a larger max_chars for more]"
        ));
    }
    Ok(text_result(text, false))
}

fn tool_convert(roots: &Roots, args: &Value) -> Result<Value, String> {
    let given = argument(args, "path")?;
    let out_given = argument(args, "out")?;
    let path = roots.resolve_read(given)?;
    let out = roots.resolve_write(out_given)?;
    let bytes = roots::read_file(&path, MAX_FILE_BYTES)?;
    let head = &bytes[..bytes.len().min(HEAD_BYTES)];
    let detection = detect::detect(&file_name_of(&path, given), head);
    let out_name = file_name_of(&out, out_given);
    let (data, mut report) = convert::convert(&detection, &bytes, &out_name)?;
    std::fs::write(&out, &data).map_err(|e| format!("cannot write `{}`: {e}", out.display()))?;
    report["path"] = json!(given);
    report["out"] = json!(out_given);
    report["resolved_out"] = json!(out.display().to_string());
    report["bytes_written"] = json!(data.len());
    Ok(text_result(report.to_string(), false))
}
