use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

use crate::state::session::SessionConfig;

fn lock_file_path() -> PathBuf {
    SessionConfig::config_path()
        .parent()
        .map(|p| p.join("instance.lock"))
        .unwrap_or_else(|| PathBuf::from("mygit-instance.lock"))
}

/// Attempts to forward CLI repo paths (or a focus ping) to an already-running MyGit instance.
/// Returns `true` if forwarded successfully so the secondary process can exit immediately.
pub fn try_forward_to_existing_instance(paths: &[PathBuf]) -> bool {
    let lock_path = lock_file_path();
    let Ok(raw) = fs::read_to_string(&lock_path) else {
        return false;
    };
    let port: u16 = match raw.trim().split(':').next().and_then(|s| s.parse().ok()) {
        Some(p) => p,
        None => return false,
    };

    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(250)) else {
        let _ = fs::remove_file(&lock_path);
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));

    if paths.is_empty() {
        let _ = writeln!(stream, "FOCUS");
    } else {
        for p in paths {
            let abs = fs::canonicalize(p).unwrap_or_else(|_| p.clone());
            // Strip Windows \\?\ verbatim prefix for cleaner display
            let cleaned = abs
                .to_string_lossy()
                .strip_prefix(r"\\?\")
                .map(ToString::to_string)
                .unwrap_or_else(|| abs.to_string_lossy().into_owned());
            let _ = writeln!(stream, "OPEN:{cleaned}");
        }
    }
    let _ = writeln!(stream, "END");
    let _ = stream.flush();

    let mut reader = BufReader::new(stream);
    let mut ack = String::new();
    reader.read_line(&mut ack).is_ok() && ack.trim() == "OK"
}

/// Starts a zero-polling loopback IPC server in a background OS thread for the primary instance.
pub fn start_ipc_server() -> Option<mpsc::Receiver<Vec<PathBuf>>> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).ok()?;
    let port = listener.local_addr().ok()?.port();
    let lock_path = lock_file_path();
    if let Some(parent) = lock_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(&lock_path, format!("{port}:{}", std::process::id()));

    let (tx, rx) = mpsc::channel::<Vec<PathBuf>>();
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let _ = conn.set_read_timeout(Some(Duration::from_secs(2)));
            let mut reader = BufReader::new(&conn);
            let mut paths = Vec::new();
            let mut line = String::new();
            while reader.read_line(&mut line).unwrap_or(0) > 0 {
                let trimmed = line.trim();
                if trimmed == "END" {
                    break;
                }
                if let Some(p) = trimmed.strip_prefix("OPEN:") {
                    if !p.is_empty() {
                        paths.push(PathBuf::from(p));
                    }
                }
                line.clear();
            }
            let mut writer = conn;
            let _ = writeln!(writer, "OK");
            let _ = writer.flush();
            if tx.send(paths).is_err() {
                break;
            }
        }
    });

    Some(rx)
}
