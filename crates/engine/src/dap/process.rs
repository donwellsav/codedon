//! The attach process browser's read-only enumeration (phase B4c).
//!
//! The engine lists the processes the OS exposes to **this unprivileged user**; it never opens a
//! process handle, never asks for elevation and never signals anything. That is the whole security
//! property of the attach picker: it is an inventory, and the attach itself still passes the
//! configuration validator and the adapter's own policy.
//!
//! | platform | source | architecture |
//! | --- | --- | --- |
//! | Windows | `powershell.exe -NoProfile -NonInteractive -Command …` (fell back to `tasklist`) | the PE machine of the executable path, when the OS exposes it |
//! | Linux | `/proc/<pid>/{comm,exe}` | the ELF `e_machine` of the executable link |
//! | macOS | `/bin/ps -axo pid=,comm=` | the Mach-O `cputype` of the executable path, when readable |
//!
//! Every listing is bounded by the caller; a protected process whose executable cannot be read has
//! an **unknown** architecture rather than a fabricated one. A platform or tool failure is a typed
//! `unavailable` refusal, never an empty "there are no processes" success.

use std::path::Path;

/// The header bytes needed to identify an ELF/PE/Mach-O executable's architecture.
const HEADER_BYTES: usize = 64;

/// One row of the enumeration, before the route's filter/page projection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ProcessRow {
    /// The OS process id.
    pub pid: u32,
    /// The process/image name.
    pub name: String,
    /// The architecture when the executable header was readable.
    pub arch: Option<String>,
}

/// Enumerate the current user's processes. The caller bounds the result; this function bounds its
/// own child process with [`PROCESS_PROBE_TIMEOUT`].
pub(super) async fn enumerate_processes() -> Result<Vec<ProcessRow>, String> {
    #[cfg(windows)]
    {
        windows::enumerate().await
    }
    #[cfg(target_os = "linux")]
    {
        tokio::task::spawn_blocking(linux::enumerate)
            .await
            .map_err(|error| format!("the process listing task failed: {error}"))?
    }
    #[cfg(target_os = "macos")]
    {
        macos::enumerate().await
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        Err("process listing is not implemented on this platform".to_string())
    }
}

/// Read the executable's header and return its canonical architecture label, when recognized.
fn arch_of_executable(path: &Path) -> Option<String> {
    let mut file = std::fs::File::open(path).ok()?;
    let mut header = [0_u8; HEADER_BYTES];
    let read = std::io::Read::read(&mut file, &mut header).ok()?;
    if read >= 20 && &header[0..4] == b"\x7fELF" {
        // ELF: e_machine is a little-endian u16 at offset 18 (all supported hosts are LE).
        let machine = u16::from_le_bytes([header[18], header[19]]);
        return elf_machine(machine).map(str::to_string);
    }
    if read >= 4 {
        let magic = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
        // Mach-O 64-bit little-endian magic (0xfeedfacf) or 32-bit (0xfeedface).
        if magic == 0xfeed_facf || magic == 0xfeed_face {
            let cpu = u32::from_le_bytes([header[4], header[5], header[6], header[7]]);
            return macho_cpu(cpu).map(str::to_string);
        }
    }
    if read >= 64 && &header[0..2] == b"MZ" {
        let offset = u32::from_le_bytes([header[0x3c], header[0x3d], header[0x3e], header[0x3f]]);
        let mut pe = [0_u8; 6];
        use std::io::{Read as _, Seek as _};
        file.seek(std::io::SeekFrom::Start(u64::from(offset)))
            .ok()?;
        file.read_exact(&mut pe).ok()?;
        if &pe[0..4] == b"PE\0\0" {
            let machine = u16::from_le_bytes([pe[4], pe[5]]);
            return pe_machine(machine).map(str::to_string);
        }
    }
    None
}

fn elf_machine(machine: u16) -> Option<&'static str> {
    match machine {
        3 => Some("x86"),
        40 => Some("arm"),
        62 => Some("x86_64"),
        183 => Some("aarch64"),
        243 => Some("riscv64"),
        _ => None,
    }
}

fn pe_machine(machine: u16) -> Option<&'static str> {
    match machine {
        0x014c => Some("x86"),
        0x01c4 => Some("arm"),
        0x8664 => Some("x86_64"),
        0xaa64 => Some("aarch64"),
        0x0200 => Some("ia64"),
        _ => None,
    }
}

fn macho_cpu(cpu: u32) -> Option<&'static str> {
    // `CPU_TYPE_X86_64 = 0x0100_0007`, `CPU_TYPE_ARM64 = 0x0100_000c`, older 32-bit values lower.
    match cpu {
        0x0000_0007 => Some("x86"),
        0x0000_000c => Some("arm"),
        0x0100_0007 => Some("x86_64"),
        0x0100_000c => Some("aarch64"),
        _ => None,
    }
}

/// The name shown for an executable path (`python.exe`), falling back to the OS name.
fn image_name(path: &Path, fallback: &str) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| fallback.to_string())
}

// ── Windows ─────────────────────────────────────────────────────────────────────────────────

#[cfg(windows)]
mod windows {
    use std::path::PathBuf;
    use std::time::Duration;

    use tokio::process::Command;

    use super::{ProcessRow, arch_of_executable, image_name};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    /// `Get-Process` exposes the image path (for an accessible process) and no elevation is needed.
    const POWERSHELL_SCRIPT: &str = "Get-Process | ForEach-Object { $p = $_; $path = \"\"; \
        try { $path = $p.Path } catch {}; [pscustomobject]@{ Id = $p.Id; Name = $p.ProcessName; \
        Path = $path } } | ConvertTo-Csv -NoTypeInformation";
    const POWERSHELL_TIMEOUT: Duration = Duration::from_secs(15);

    pub(super) async fn enumerate() -> Result<Vec<ProcessRow>, String> {
        match powershell_rows().await {
            Ok(rows) => Ok(rows),
            // A locked-down host may refuse to start Windows PowerShell; `tasklist` is the OS's
            // simpler inventory and still answers pid + image name (architecture then unknown).
            Err(error) => {
                tracing::warn!(error = %error, "dap.processes_powershell_unavailable");
                tasklist_rows().await
            }
        }
    }

    async fn powershell_rows() -> Result<Vec<ProcessRow>, String> {
        let system_root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
        let powershell =
            format!("{system_root}\\System32\\WindowsPowerShell\\v1.0\\powershell.exe");
        let program = if std::path::Path::new(&powershell).is_file() {
            powershell
        } else {
            "powershell.exe".to_string()
        };
        let mut command = Command::new(program);
        command
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                POWERSHELL_SCRIPT,
            ])
            .env_clear()
            .env("SystemRoot", &system_root)
            .env("WINDIR", &system_root)
            .env("PATH", format!("{system_root}\\System32"))
            .env("PATHEXT", ".COM;.EXE;.BAT;.CMD")
            .kill_on_drop(true);
        {
            use std::os::windows::process::CommandExt;
            command.as_std_mut().creation_flags(CREATE_NO_WINDOW);
        }
        let output = tokio::time::timeout(POWERSHELL_TIMEOUT, command.output())
            .await
            .map_err(|_| "the PowerShell process listing timed out".to_string())?
            .map_err(|error| format!("cannot start Windows PowerShell: {error}"))?;
        if !output.status.success() {
            let tail = String::from_utf8_lossy(&output.stderr);
            return Err(format!(
                "Windows PowerShell exited with {}: {}",
                output.status,
                tail.trim()
            ));
        }
        let text = String::from_utf8_lossy(&output.stdout);
        let mut paths: Vec<(u32, String, Option<PathBuf>)> = Vec::new();
        for line in text.lines() {
            let fields = parse_csv_line(line);
            if fields.len() < 3 || fields[0] == "Id" {
                continue;
            }
            let Ok(pid) = fields[0].parse::<u32>() else {
                continue;
            };
            let name = fields[1].clone();
            let path = PathBuf::from(&fields[2])
                .is_file()
                .then(|| PathBuf::from(&fields[2]));
            paths.push((pid, name, path));
        }
        let rows = tokio::task::spawn_blocking(move || {
            paths
                .into_iter()
                .map(|(pid, name, path)| ProcessRow {
                    pid,
                    arch: path.as_deref().and_then(arch_of_executable),
                    name: match &path {
                        Some(path) => image_name(path, &name),
                        None => name,
                    },
                })
                .collect()
        })
        .await
        .map_err(|error| format!("the process projection task failed: {error}"))?;
        Ok(rows)
    }

    async fn tasklist_rows() -> Result<Vec<ProcessRow>, String> {
        let mut command = Command::new("tasklist.exe");
        command.args(["/FO", "CSV", "/NH"]).kill_on_drop(true);
        {
            use std::os::windows::process::CommandExt;
            command.as_std_mut().creation_flags(CREATE_NO_WINDOW);
        }
        let output = tokio::time::timeout(POWERSHELL_TIMEOUT, command.output())
            .await
            .map_err(|_| "the tasklist process listing timed out".to_string())?
            .map_err(|error| format!("cannot run tasklist.exe: {error}"))?;
        if !output.status.success() {
            return Err(format!("tasklist.exe exited with {}", output.status));
        }
        let text = String::from_utf8_lossy(&output.stdout);
        let mut rows = Vec::new();
        for line in text.lines() {
            let fields = parse_csv_line(line);
            if fields.len() < 2 {
                continue;
            }
            let Ok(pid) = fields[1].parse::<u32>() else {
                continue;
            };
            rows.push(ProcessRow {
                pid,
                name: fields[0].clone(),
                arch: None,
            });
        }
        Ok(rows)
    }

    /// A minimal RFC 4180 reader for the `ConvertTo-Csv`/`tasklist` output (quotes, doubled quotes,
    /// embedded commas). `ConvertTo-Csv` writes one line per row; a field never spans lines here.
    fn parse_csv_line(line: &str) -> Vec<String> {
        let mut fields = Vec::new();
        let mut field = String::new();
        let mut quoted = false;
        let mut chars = line.chars().peekable();
        while let Some(character) = chars.next() {
            match character {
                '"' if quoted && chars.peek() == Some(&'"') => {
                    chars.next();
                    field.push('"');
                }
                '"' => quoted = !quoted,
                ',' if !quoted => {
                    fields.push(std::mem::take(&mut field));
                }
                other => field.push(other),
            }
        }
        fields.push(field);
        fields
    }
}

// ── Linux ───────────────────────────────────────────────────────────────────────────────────

#[cfg(target_os = "linux")]
mod linux {
    use super::{ProcessRow, arch_of_executable, image_name};

    pub(super) fn enumerate() -> Result<Vec<ProcessRow>, String> {
        let mut rows = Vec::new();
        for entry in std::fs::read_dir("/proc")
            .map_err(|error| format!("cannot read /proc: {error}"))?
            .flatten()
        {
            let file_name = entry.file_name();
            let Ok(pid) = file_name.to_string_lossy().parse::<u32>() else {
                continue;
            };
            // `comm` is the kernel's 15-byte name; a process that races exit is skipped, not faked.
            let Ok(comm) = std::fs::read_to_string(format!("/proc/{pid}/comm")) else {
                continue;
            };
            let name = comm.trim_end_matches('\n').to_string();
            let executable = std::fs::read_link(format!("/proc/{pid}/exe")).ok();
            rows.push(ProcessRow {
                pid,
                name: match &executable {
                    Some(path) => image_name(path, &name),
                    None => name,
                },
                arch: executable.as_deref().and_then(arch_of_executable),
            });
        }
        Ok(rows)
    }
}

// ── macOS ──────────────────────────────────────────────────────────────────────────────────

#[cfg(target_os = "macos")]
mod macos {
    use std::path::PathBuf;
    use std::time::Duration;

    use tokio::process::Command;

    use super::{ProcessRow, arch_of_executable, image_name};

    const PS_TIMEOUT: Duration = Duration::from_secs(15);

    pub(super) async fn enumerate() -> Result<Vec<ProcessRow>, String> {
        let mut command = Command::new("/bin/ps");
        command
            .args(["-axo", "pid=,comm="])
            .env_clear()
            .kill_on_drop(true);
        let output = tokio::time::timeout(PS_TIMEOUT, command.output())
            .await
            .map_err(|_| "the ps process listing timed out".to_string())?
            .map_err(|error| format!("cannot run /bin/ps: {error}"))?;
        if !output.status.success() {
            return Err(format!("/bin/ps exited with {}", output.status));
        }
        let text = String::from_utf8_lossy(&output.stdout);
        let mut parsed: Vec<(u32, String, Option<PathBuf>)> = Vec::new();
        for line in text.lines() {
            let trimmed = line.trim_start();
            let Some((pid, rest)) = trimmed.split_once(char::is_whitespace) else {
                continue;
            };
            let Ok(pid) = pid.parse::<u32>() else {
                continue;
            };
            let command_path = PathBuf::from(rest.trim());
            let path = command_path.is_absolute().then_some(command_path);
            parsed.push((pid, rest.trim().to_string(), path));
        }
        let rows = tokio::task::spawn_blocking(move || {
            parsed
                .into_iter()
                .map(|(pid, comm, path)| ProcessRow {
                    pid,
                    name: match &path {
                        Some(path) => image_name(path, &comm),
                        None => comm,
                    },
                    arch: path.as_deref().and_then(arch_of_executable),
                })
                .collect()
        })
        .await
        .map_err(|error| format!("the process projection task failed: {error}"))?;
        Ok(rows)
    }
}
