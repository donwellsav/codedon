//! Adapter transport: stdio and **loopback-only** TCP, on the step-8 argv-only process guard.
//!
//! # Why two transports (research phase B4 §4.3)
//!
//! The five detected adapters do not agree: `debugpy`, `lldb-dap`, `codelldb` and `netcoredbg`
//! speak DAP over stdio by default, while `dlv dap` is **TCP-only** and announces its listener with
//! `DAP server listening at: <host>:<port>` on stdout. B4 therefore has exactly two transports and
//! one rule: **the engine connects only to a loopback address it controls**, never to a
//! user-specified host, and never binds `0.0.0.0`.
//!
//! # Process ownership
//!
//! Every adapter is spawned through [`codedon_lsp::transport::ServerProcess`] — the step-8 guard:
//! argv only (no shell), scrubbed environment, `kill_on_drop` plus a Windows Job Object
//! kill-on-close / Unix process group. Its stderr is captured into an 8 KiB tail because an
//! adapter's stderr is the first diagnostic when it fails (debugpy in stdio mode even redirects its
//! own stderr to the null device, so the protocol or the exit code is the signal there).
//!
//! Adapter **stdout** is the DAP channel for stdio; for a TCP adapter the stdout is drained into a
//! bounded log (and is where `dlv`'s listen line comes from).

use std::collections::BTreeMap;
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, BufReader};
use tokio::net::TcpStream;
use tokio::process::ChildStdout;

use codedon_lsp::transport::ServerProcess;

/// How long a TCP adapter has to become ready (research §4.3: 10 s, then kill).
pub const TCP_READY_TIMEOUT: Duration = Duration::from_secs(10);
/// The bounded adapter stdout log kept for diagnostics and the listen line.
pub const STDOUT_LOG_BYTES: usize = 64 * 1024;
/// The documented `dlv dap` readiness line prefix.
pub const LISTEN_LINE_PREFIX: &str = "DAP server listening at:";

/// Which transport an adapter speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportKind {
    /// DAP over the child's stdin/stdout.
    Stdio,
    /// DAP over a loopback TCP socket the engine connected to.
    Tcp,
}

impl TransportKind {
    /// The wire label.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Stdio => "stdio",
            Self::Tcp => "tcp",
        }
    }
}

/// How to reach the adapter once spawned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportMode {
    /// The child speaks DAP on stdin/stdout.
    Stdio,
    /// Spawn the child, read its stdout until [`LISTEN_LINE_PREFIX`], then connect to the reported
    /// **loopback** address. This is `dlv dap --listen 127.0.0.1:0`.
    ListenLine,
    /// Spawn the child with a port the engine chose, then poll-connect to `127.0.0.1:<port>` until
    /// ready or [`TCP_READY_TIMEOUT`]. Used for the TCP overrides.
    ExplicitPort {
        /// The loopback port passed to the adapter.
        port: u16,
    },
}

/// Everything needed to spawn one adapter process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterLaunch {
    /// The adapter id (`python`, `go`, …) for diagnostics.
    pub adapter: String,
    /// The argv to spawn (already detected/overridden). Never shell-interpreted.
    pub argv: Vec<String>,
    /// The working directory (the trusted workspace root).
    pub cwd: Option<PathBuf>,
    /// Extra environment variables from the user's launch config.
    pub env: BTreeMap<String, String>,
    /// The transport.
    pub transport: TransportMode,
}

/// A spawned adapter with its DAP read/write halves.
pub struct ConnectedProcess {
    /// The adapter id.
    pub adapter: String,
    /// The process guard: pid, stderr tail, tree-kill.
    pub process: Arc<ServerProcess>,
    /// The DAP byte reader.
    pub reader: Box<dyn AsyncRead + Unpin + Send>,
    /// The DAP byte writer.
    pub writer: Box<dyn AsyncWrite + Unpin + Send>,
    /// Which transport was actually established.
    pub kind: TransportKind,
    /// The readiness line, when the listen-line handshake was used.
    pub listen_line: Option<String>,
    /// The bounded adapter stdout log (drained for TCP adapters).
    pub stdout_log: Arc<Mutex<String>>,
}

impl std::fmt::Debug for ConnectedProcess {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ConnectedProcess")
            .field("adapter", &self.adapter)
            .field("kind", &self.kind)
            .field("pid", &self.process.pid())
            .finish_non_exhaustive()
    }
}

impl ConnectedProcess {
    /// The adapter's stdout log (listen line and adapter diagnostics).
    #[must_use]
    pub fn stdout_log(&self) -> String {
        self.stdout_log
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

/// Why an adapter could not be started or reached.
#[derive(Debug, thiserror::Error)]
pub enum TransportError {
    /// The argv-only spawn failed.
    #[error("cannot start the debug adapter: {0}")]
    Spawn(String),
    /// The adapter never printed a ready line.
    #[error("the adapter did not announce a DAP listener within {} ms", TCP_READY_TIMEOUT.as_millis())]
    NotReady,
    /// A printed listener was not a loopback address (refused, never connected).
    #[error("the adapter announced a non-loopback DAP listener {0:?}; refusing to connect")]
    NonLoopback(String),
    /// A printed listener could not be parsed.
    #[error("the adapter's readiness line is not a loopback host:port: {0:?}")]
    MalformedListener(String),
    /// The TCP connection failed.
    #[error("cannot connect to the adapter's loopback listener: {0}")]
    Connect(String),
}

impl TransportError {
    /// The wire error code the engine maps this failure onto.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::NotReady => "dap_adapter_not_ready",
            Self::NonLoopback(_) | Self::MalformedListener(_) => "dap_adapter_failed",
            Self::Spawn(_) | Self::Connect(_) => "dap_adapter_failed",
        }
    }
}

/// Spawn an adapter and connect to its DAP channel.
pub async fn spawn(launch: &AdapterLaunch) -> Result<ConnectedProcess, TransportError> {
    let (process, stdin, stdout) =
        ServerProcess::spawn(&launch.argv, launch.cwd.as_deref(), &launch.env)
            .map_err(|error| TransportError::Spawn(error.to_string()))?;
    match &launch.transport {
        TransportMode::Stdio => Ok(ConnectedProcess {
            adapter: launch.adapter.clone(),
            process,
            reader: Box::new(stdout),
            writer: Box::new(stdin),
            kind: TransportKind::Stdio,
            listen_line: None,
            stdout_log: Arc::new(Mutex::new(String::new())),
        }),
        TransportMode::ListenLine => {
            let stdout_log = Arc::new(Mutex::new(String::new()));
            let (address, listen_line) = read_listen_line(stdout, Arc::clone(&stdout_log)).await?;
            let stream = TcpStream::connect(address)
                .await
                .map_err(|error| TransportError::Connect(format!("{address}: {error}")))?;
            let (read_half, write_half) = stream.into_split();
            Ok(ConnectedProcess {
                adapter: launch.adapter.clone(),
                process,
                reader: Box::new(read_half),
                writer: Box::new(write_half),
                kind: TransportKind::Tcp,
                listen_line: Some(listen_line),
                stdout_log,
            })
        }
        TransportMode::ExplicitPort { port } => {
            let stdout_log = Arc::new(Mutex::new(String::new()));
            drain_stdout(stdout, Arc::clone(&stdout_log));
            let address = SocketAddr::from(([127, 0, 0, 1], *port));
            let deadline = tokio::time::Instant::now() + TCP_READY_TIMEOUT;
            loop {
                match TcpStream::connect(address).await {
                    Ok(stream) => {
                        let (read_half, write_half) = stream.into_split();
                        return Ok(ConnectedProcess {
                            adapter: launch.adapter.clone(),
                            process,
                            reader: Box::new(read_half),
                            writer: Box::new(write_half),
                            kind: TransportKind::Tcp,
                            listen_line: None,
                            stdout_log,
                        });
                    }
                    Err(_) if tokio::time::Instant::now() < deadline => {
                        tokio::time::sleep(Duration::from_millis(50)).await;
                    }
                    Err(error) => {
                        process.kill_tree().await;
                        return Err(TransportError::Connect(format!("{address}: {error}")));
                    }
                }
            }
        }
    }
}

/// Read stdout lines until the documented `dlv` readiness line, with a 10 s / 64 KiB bound.
async fn read_listen_line(
    stdout: BufReader<ChildStdout>,
    log: Arc<Mutex<String>>,
) -> Result<(SocketAddr, String), TransportError> {
    let mut reader = stdout;
    let mut line = String::new();
    let started = tokio::time::Instant::now();
    loop {
        if started.elapsed() > TCP_READY_TIMEOUT {
            return Err(TransportError::NotReady);
        }
        line.clear();
        let read = tokio::time::timeout(
            TCP_READY_TIMEOUT.saturating_sub(started.elapsed()),
            reader.read_line(&mut line),
        )
        .await;
        match read {
            Ok(Ok(0)) => return Err(TransportError::NotReady),
            Ok(Ok(_)) => {
                append_bounded(&log, &line);
                if let Some(rest) = line.trim().strip_prefix(LISTEN_LINE_PREFIX) {
                    let address = parse_loopback_address(rest.trim())?;
                    // Keep draining the rest of stdout so the adapter can never block on a full
                    // pipe while the session runs.
                    drain_stdout(reader, Arc::clone(&log));
                    return Ok((address, line.trim().to_string()));
                }
            }
            Ok(Err(error)) => {
                return Err(TransportError::Spawn(format!(
                    "read adapter stdout: {error}"
                )));
            }
            Err(_) => return Err(TransportError::NotReady),
        }
    }
}

fn drain_stdout(
    mut reader: BufReader<ChildStdout>,
    log: Arc<Mutex<String>>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut line = String::new();
        loop {
            line.clear();
            match reader.read_line(&mut line).await {
                Ok(0) | Err(_) => break,
                Ok(_) => append_bounded(&log, &line),
            }
        }
    })
}

fn append_bounded(log: &Arc<Mutex<String>>, text: &str) {
    let mut guard = log
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard.push_str(text);
    if guard.len() > STDOUT_LOG_BYTES {
        let excess = guard.len() - STDOUT_LOG_BYTES;
        let cut = guard
            .char_indices()
            .map(|(index, _)| index)
            .find(|index| *index >= excess)
            .unwrap_or(0);
        guard.drain(..cut);
    }
}

/// Parse the host:port an adapter printed and refuse anything that is not loopback.
pub fn parse_loopback_address(raw: &str) -> Result<SocketAddr, TransportError> {
    let trimmed = raw.trim().trim_matches(['"', '\'']);
    if let Ok(address) = trimmed.parse::<SocketAddr>() {
        return if address.ip().is_loopback() {
            Ok(address)
        } else {
            Err(TransportError::NonLoopback(trimmed.to_string()))
        };
    }
    // `host:port` where host is a name (`localhost`) or an unbracketed IPv6 loopback.
    let Some((host, port)) = trimmed.rsplit_once(':') else {
        return Err(TransportError::MalformedListener(trimmed.to_string()));
    };
    let port: u16 = port
        .parse()
        .map_err(|_| TransportError::MalformedListener(trimmed.to_string()))?;
    if host.eq_ignore_ascii_case("localhost") {
        return Ok(SocketAddr::from(([127, 0, 0, 1], port)));
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        return if ip.is_loopback() {
            Ok(SocketAddr::new(ip, port))
        } else {
            Err(TransportError::NonLoopback(trimmed.to_string()))
        };
    }
    match (host, port).to_socket_addrs() {
        Ok(mut addresses) => match addresses.next() {
            Some(address) if address.ip().is_loopback() => Ok(address),
            Some(address) => Err(TransportError::NonLoopback(address.to_string())),
            None => Err(TransportError::MalformedListener(trimmed.to_string())),
        },
        Err(_) => Err(TransportError::MalformedListener(trimmed.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_loopback_listener_is_accepted_in_every_documented_shape() {
        assert_eq!(
            parse_loopback_address("127.0.0.1:43210").expect("ipv4"),
            SocketAddr::from(([127, 0, 0, 1], 43210))
        );
        assert_eq!(
            parse_loopback_address("localhost:43210").expect("localhost"),
            SocketAddr::from(([127, 0, 0, 1], 43210))
        );
        assert_eq!(
            parse_loopback_address("[::1]:43210").expect("ipv6"),
            SocketAddr::from(([0, 0, 0, 0, 0, 0, 0, 1], 43210))
        );
        assert_eq!(
            parse_loopback_address("::1:43210").expect("unbracketed ipv6"),
            SocketAddr::from(([0, 0, 0, 0, 0, 0, 0, 1], 43210))
        );
    }

    #[test]
    fn a_non_loopback_or_malformed_listener_is_refused() {
        assert!(matches!(
            parse_loopback_address("0.0.0.0:43210"),
            Err(TransportError::NonLoopback(_))
        ));
        assert!(matches!(
            parse_loopback_address("192.168.1.5:43210"),
            Err(TransportError::NonLoopback(_))
        ));
        assert!(matches!(
            parse_loopback_address("nonsense"),
            Err(TransportError::MalformedListener(_))
        ));
        assert!(matches!(
            parse_loopback_address("127.0.0.1:not-a-port"),
            Err(TransportError::MalformedListener(_))
        ));
    }

    #[test]
    fn the_documented_dlv_prefix_is_the_only_readiness_contract() {
        let line = format!("{LISTEN_LINE_PREFIX} 127.0.0.1:12345");
        let rest = line
            .trim()
            .strip_prefix(LISTEN_LINE_PREFIX)
            .expect("prefix");
        assert_eq!(
            parse_loopback_address(rest.trim()).expect("address"),
            SocketAddr::from(([127, 0, 0, 1], 12345))
        );
    }
}
