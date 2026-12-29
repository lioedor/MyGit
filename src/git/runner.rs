use std::collections::VecDeque;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use chrono::Local;

use crate::git::types::CommandLogEntry;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const MAX_LOG_ENTRIES: usize = 120;

pub type CommandLogSink = Arc<Mutex<VecDeque<CommandLogEntry>>>;
pub type ActivePidSlot = Arc<Mutex<Option<u32>>>;

#[cfg(target_os = "macos")]
/// Augments `PATH` when launched from macOS Finder/Dock so Homebrew git/ssh/code are always found.
pub(crate) fn macos_augmented_path() -> String {
    let cur = std::env::var("PATH").unwrap_or_default();
    let mut parts: Vec<&str> = Vec::new();
    for extra in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"] {
        if !cur.split(':').any(|p| p == extra) {
            parts.push(extra);
        }
    }
    if !cur.is_empty() {
        parts.push(&cur);
    }
    parts.join(":")
}

/// Checks whether a git invocation performs remote network I/O and should inherit system proxy env.
fn is_network_git_command(args: &[&str]) -> bool {
    let mut skip_next = false;
    for &arg in args {
        if skip_next {
            skip_next = false;
            continue;
        }
        if arg == "-c" || arg == "-C" || arg == "--git-dir" || arg == "--work-tree" {
            skip_next = true;
            continue;
        }
        if arg.starts_with('-') {
            continue;
        }
        return matches!(
            arg,
            "fetch" | "pull" | "push" | "clone" | "ls-remote" | "submodule" | "remote"
        );
    }
    false
}

/// Parses `scutil --proxy` output into standard proxy environment variables (`http_proxy`,
/// `https_proxy`, `all_proxy`, `no_proxy` and uppercase equivalents).
#[cfg(any(target_os = "macos", test))]
fn parse_scutil_proxy(raw: &str) -> Vec<(String, String)> {
    let mut http_enable = false;
    let mut http_host = String::new();
    let mut http_port = String::new();
    let mut https_enable = false;
    let mut https_host = String::new();
    let mut https_port = String::new();
    let mut socks_enable = false;
    let mut socks_host = String::new();
    let mut socks_port = String::new();
    let mut exceptions: Vec<String> = Vec::new();
    let mut in_exceptions = false;

    for line in raw.lines() {
        let trimmed = line.trim();
        if in_exceptions {
            if trimmed == "}" {
                in_exceptions = false;
                continue;
            }
            if let Some((_, val)) = trimmed.split_once(':') {
                let v = val.trim();
                if !v.is_empty() && v != "<local>" {
                    exceptions.push(v.to_string());
                }
            }
            continue;
        }
        if trimmed.starts_with("ExceptionsList") && trimmed.contains('{') {
            in_exceptions = true;
            continue;
        }
        let Some((key, val)) = trimmed.split_once(':') else {
            continue;
        };
        let key = key.trim();
        let val = val.trim();
        match key {
            "HTTPEnable" => http_enable = val == "1",
            "HTTPProxy" => http_host = val.to_string(),
            "HTTPPort" => http_port = val.to_string(),
            "HTTPSEnable" => https_enable = val == "1",
            "HTTPSProxy" => https_host = val.to_string(),
            "HTTPSPort" => https_port = val.to_string(),
            "SOCKSEnable" => socks_enable = val == "1",
            "SOCKSProxy" => socks_host = val.to_string(),
            "SOCKSPort" => socks_port = val.to_string(),
            _ => {}
        }
    }

    let mut envs = Vec::new();
    let has_http = http_enable && !http_host.is_empty() && !http_port.is_empty();
    let has_https = https_enable && !https_host.is_empty() && !https_port.is_empty();
    let has_socks = socks_enable && !socks_host.is_empty() && !socks_port.is_empty();

    if has_http {
        let url = format!("http://{http_host}:{http_port}");
        envs.push(("http_proxy".to_string(), url.clone()));
        envs.push(("HTTP_PROXY".to_string(), url));
    }
    if has_https {
        let url = format!("http://{https_host}:{https_port}");
        envs.push(("https_proxy".to_string(), url.clone()));
        envs.push(("HTTPS_PROXY".to_string(), url));
    }
    if has_socks && !has_http && !has_https {
        let url = format!("socks5h://{socks_host}:{socks_port}");
        envs.push(("all_proxy".to_string(), url.clone()));
        envs.push(("ALL_PROXY".to_string(), url));
    }
    if !envs.is_empty() && !exceptions.is_empty() {
        let no_proxy = exceptions.join(",");
        envs.push(("no_proxy".to_string(), no_proxy.clone()));
        envs.push(("NO_PROXY".to_string(), no_proxy));
    }
    envs
}

#[cfg(target_os = "macos")]
/// Reads macOS System Proxy (`scutil --proxy`) with a 5-second cache so GUI launches from
/// Finder/Dock automatically respect Clash/Surge/VPN system proxies without overriding shell env.
fn macos_system_proxy_envs() -> Vec<(String, String)> {
    // Respect explicit proxy env vars if already inherited from terminal / launchctl
    for key in [
        "http_proxy",
        "HTTP_PROXY",
        "https_proxy",
        "HTTPS_PROXY",
        "all_proxy",
        "ALL_PROXY",
    ] {
        if std::env::var(key).is_ok_and(|v| !v.trim().is_empty()) {
            return Vec::new();
        }
    }

    static CACHE: OnceLock<Mutex<Option<(Instant, Vec<(String, String)>)>>> = OnceLock::new();
    let lock = CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(guard) = lock.lock() {
        if let Some((at, cached)) = guard.as_ref() {
            if at.elapsed() < Duration::from_secs(5) {
                return cached.clone();
            }
        }
    }

    let parsed = Command::new("/usr/sbin/scutil")
        .arg("--proxy")
        .stdin(Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| parse_scutil_proxy(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or_default();

    if let Ok(mut guard) = lock.lock() {
        *guard = Some((Instant::now(), parsed.clone()));
    }
    parsed
}

/// Kills an active git subprocess tree cleanly (used by Status Bar Cancel button).
pub fn kill_active_pid(slot: &ActivePidSlot) -> bool {
    let pid = slot.lock().ok().and_then(|mut g| g.take());
    let Some(pid) = pid else {
        return false;
    };
    #[cfg(windows)]
    {
        let mut cmd = Command::new("taskkill");
        cmd.args(["/F", "/T", "/PID", &pid.to_string()])
            .creation_flags(CREATE_NO_WINDOW);
        let _ = cmd.status();
        return true;
    }
    #[cfg(not(windows))]
    {
        let _ = Command::new("kill").args(["-9", &pid.to_string()]).status();
        true
    }
}

#[derive(Debug, Clone)]
pub struct GitOutput {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: i32,
    #[allow(dead_code)]
    pub duration_ms: u64,
}

impl GitOutput {
    pub fn success(&self) -> bool {
        self.exit_code == 0
    }

    pub fn combined_error(&self) -> String {
        let s = self.stderr.trim();
        if !s.is_empty() {
            s.to_string()
        } else {
            self.stdout.trim().to_string()
        }
    }
}

/// Executes system `git` CLI commands safely for huge repositories and records every invocation.
#[derive(Clone)]
pub struct GitRunner {
    repo_path: PathBuf,
    repo_label: String,
    log_sink: Option<CommandLogSink>,
    pid_slot: Option<ActivePidSlot>,
}

impl GitRunner {
    pub fn new(repo_path: impl Into<PathBuf>, log_sink: Option<CommandLogSink>) -> Self {
        let repo_path = repo_path.into();
        let repo_label = repo_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("repo")
            .to_string();
        Self {
            repo_path,
            repo_label,
            log_sink,
            pid_slot: None,
        }
    }

    pub fn with_pid_slot(mut self, slot: ActivePidSlot) -> Self {
        self.pid_slot = Some(slot);
        self
    }

    pub fn repo_path(&self) -> &Path {
        &self.repo_path
    }

    /// Execute a read-only git command with `--no-optional-locks` to avoid contending with `index.lock`.
    pub fn run_readonly(&self, args: &[&str]) -> Result<GitOutput> {
        let mut full_args = Vec::with_capacity(args.len() + 3);
        full_args.push("--no-optional-locks");
        full_args.push("-c");
        full_args.push("core.quotepath=false");
        full_args.extend_from_slice(args);
        self.exec(&full_args, None, &[("GIT_OPTIONAL_LOCKS", "0")], true)
    }

    /// Execute a mutating git command without optional-locks flag.
    pub fn run_write(&self, args: &[&str]) -> Result<GitOutput> {
        let mut full_args = Vec::with_capacity(args.len() + 2);
        full_args.push("-c");
        full_args.push("core.quotepath=false");
        full_args.extend_from_slice(args);
        self.exec(&full_args, None, &[], false)
    }

    /// Execute a mutating git command feeding `stdin_data` (used for hunk/line `git apply`).
    pub fn run_write_with_stdin(&self, args: &[&str], stdin_data: &str) -> Result<GitOutput> {
        let mut full_args = Vec::with_capacity(args.len() + 2);
        full_args.push("-c");
        full_args.push("core.quotepath=false");
        full_args.extend_from_slice(args);
        self.exec(&full_args, Some(stdin_data), &[], false)
    }

    /// Execute a mutating git command with extra environment variables (used for non-interactive rebase).
    pub fn run_write_with_env(&self, args: &[&str], envs: &[(&str, &str)]) -> Result<GitOutput> {
        let mut full_args = Vec::with_capacity(args.len() + 2);
        full_args.push("-c");
        full_args.push("core.quotepath=false");
        full_args.extend_from_slice(args);
        self.exec(&full_args, None, envs, false)
    }

    /// Convenience helper that turns non-zero exit into an `anyhow::Error`.
    pub fn run_write_checked(&self, args: &[&str]) -> Result<GitOutput> {
        let out = self.run_write(args)?;
        if !out.success() {
            bail!("git {} failed: {}", args.join(" "), out.combined_error());
        }
        Ok(out)
    }

    fn exec(
        &self,
        args: &[&str],
        stdin_data: Option<&str>,
        envs: &[(&str, &str)],
        readonly: bool,
    ) -> Result<GitOutput> {
        let start = Instant::now();
        let mut cmd = Command::new("git");
        cmd.current_dir(&self.repo_path)
            .args(args)
            .env("LC_ALL", "C")
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        if stdin_data.is_some() {
            cmd.stdin(Stdio::piped());
        } else {
            cmd.stdin(Stdio::null());
        }

        for (k, v) in envs {
            cmd.env(k, v);
        }

        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);

        #[cfg(target_os = "macos")]
        {
            cmd.env("PATH", macos_augmented_path());
            if is_network_git_command(args) {
                for (k, v) in macos_system_proxy_envs() {
                    cmd.env(k, v);
                }
            }
        }

        let mut child = cmd
            .spawn()
            .with_context(|| format!("failed to spawn git in {}", self.repo_path.display()))?;

        if let Some(slot) = &self.pid_slot {
            if let Ok(mut g) = slot.lock() {
                *g = Some(child.id());
            }
        }

        if let Some(data) = stdin_data {
            if let Some(mut stdin) = child.stdin.take() {
                stdin.write_all(data.as_bytes())?;
            }
        }

        let output = child.wait_with_output()?;
        if let Some(slot) = &self.pid_slot {
            if let Ok(mut g) = slot.lock() {
                *g = None;
            }
        }
        let duration_ms = start.elapsed().as_millis() as u64;
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        let exit_code = output.status.code().unwrap_or(-1);

        let display_cmd = format_display_command(args, readonly);
        let preview = if exit_code == 0 {
            summarize_output(&stdout, &stderr)
        } else {
            summarize_output(&stderr, &stdout)
        };

        if let Some(sink) = &self.log_sink {
            if let Ok(mut guard) = sink.lock() {
                guard.push_front(CommandLogEntry {
                    timestamp: Local::now().format("%H:%M:%S").to_string(),
                    repo_label: self.repo_label.clone(),
                    command: display_cmd,
                    duration_ms,
                    ok: exit_code == 0,
                    output_preview: preview,
                });
                while guard.len() > MAX_LOG_ENTRIES {
                    guard.pop_back();
                }
            }
        }

        Ok(GitOutput {
            stdout,
            stderr,
            exit_code,
            duration_ms,
        })
    }
}

fn format_display_command(args: &[&str], _readonly: bool) -> String {
    let mut cleaned = Vec::with_capacity(args.len());
    let mut skip_next = false;
    for &arg in args {
        if skip_next {
            skip_next = false;
            continue;
        }
        if arg == "-c" {
            skip_next = true;
            continue;
        }
        if arg.contains(' ') {
            cleaned.push(format!("\"{arg}\""));
        } else {
            cleaned.push(arg.to_string());
        }
    }
    format!("git {}", cleaned.join(" "))
}

fn summarize_output(primary: &str, fallback: &str) -> String {
    let raw = if !primary.trim().is_empty() {
        primary.trim()
    } else {
        fallback.trim()
    };
    if raw.is_empty() {
        return "(ok)".to_string();
    }
    let cleaned: String = raw
        .lines()
        .take(2)
        .collect::<Vec<_>>()
        .join(" | ")
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return "(ok)".to_string();
    }
    if trimmed.chars().count() > 64 {
        let mut out: String = trimmed.chars().take(64).collect();
        out.push('…');
        out
    } else {
        trimmed.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scutil_proxy_parser_extracts_http_https_and_exceptions() {
        let sample = r#"
<dictionary> {
  ExceptionsList : <array> {
    0 : 127.0.0.1
    1 : localhost
    2 : *.local
    3 : <local>
  }
  HTTPEnable : 1
  HTTPPort : 7897
  HTTPProxy : 127.0.0.1
  HTTPSEnable : 1
  HTTPSPort : 7897
  HTTPSProxy : 127.0.0.1
  SOCKSEnable : 1
  SOCKSPort : 7897
  SOCKSProxy : 127.0.0.1
}
"#;
        let envs = parse_scutil_proxy(sample);
        assert!(envs.contains(&("http_proxy".into(), "http://127.0.0.1:7897".into())));
        assert!(envs.contains(&("https_proxy".into(), "http://127.0.0.1:7897".into())));
        assert!(envs.contains(&("no_proxy".into(), "127.0.0.1,localhost,*.local".into())));
        assert!(!envs.iter().any(|(k, _)| k.eq_ignore_ascii_case("all_proxy")));
    }

    #[test]
    fn scutil_proxy_parser_falls_back_to_socks5h_when_only_socks_enabled() {
        let sample = r#"
<dictionary> {
  HTTPEnable : 0
  HTTPSEnable : 0
  SOCKSEnable : 1
  SOCKSPort : 1080
  SOCKSProxy : 127.0.0.1
}
"#;
        let envs = parse_scutil_proxy(sample);
        assert!(envs.contains(&("all_proxy".into(), "socks5h://127.0.0.1:1080".into())));
        assert!(envs.contains(&("ALL_PROXY".into(), "socks5h://127.0.0.1:1080".into())));
    }

    #[test]
    fn detects_network_git_commands() {
        assert!(is_network_git_command(&["-c", "core.quotepath=false", "fetch", "origin"]));
        assert!(is_network_git_command(&["--no-optional-locks", "pull", "--rebase"]));
        assert!(is_network_git_command(&["-c", "core.quotepath=false", "push", "origin", "main"]));
        assert!(!is_network_git_command(&["--no-optional-locks", "status", "--porcelain=v2"]));
        assert!(!is_network_git_command(&["-c", "core.quotepath=false", "diff", "--", "a.rs"]));
    }
}
