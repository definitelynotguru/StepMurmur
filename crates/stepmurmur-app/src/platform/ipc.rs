//! Single-instance IPC over a Unix socket, used for activation and pill commands.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::process::current_uid;

const SOCKET_FILE_NAME: &str = "stepmurmur.sock";
const WRITE_TIMEOUT: Duration = Duration::from_millis(250);
const CLIENT_READ_TIMEOUT: Duration = Duration::from_millis(250);

/// A command another process can hand to the running instance.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IpcCommand {
    Activate,
    ToggleDictation,
    StartVoiceEdit,
    ShowPill,
    HidePill,
}

/// The single-instance socket path: `$XDG_RUNTIME_DIR/stepmurmur.sock`, with a per-user temp
/// directory fallback when the session runtime directory is missing.
pub fn socket_path() -> PathBuf {
    match std::env::var_os("XDG_RUNTIME_DIR").filter(|dir| !dir.is_empty()) {
        Some(runtime_dir) => PathBuf::from(runtime_dir).join(SOCKET_FILE_NAME),
        None => std::env::temp_dir().join(format!("stepmurmur-{}.sock", current_uid())),
    }
}

/// Sends `command` to the instance listening on `path`.
pub fn send_command_to(path: &Path, command: &IpcCommand) -> bool {
    let Ok(mut stream) = UnixStream::connect(path) else { return false };
    let _ = stream.set_write_timeout(Some(WRITE_TIMEOUT));
    let Ok(mut line) = serde_json::to_vec(command) else { return false };
    line.push(b'\n');
    stream.write_all(&line).is_ok()
}

/// Sends `command` to the instance on [`socket_path`].
pub fn send_command(command: &IpcCommand) -> bool {
    send_command_to(&socket_path(), command)
}

/// Owns the listening socket and dispatches each received command on a background thread.
pub struct SingleInstanceServer {
    path: PathBuf,
    running: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl SingleInstanceServer {
    /// Binds `path`, refusing to steal a socket that a live instance is already serving.
    pub fn bind(
        path: PathBuf,
        on_command: Arc<dyn Fn(IpcCommand) + Send + Sync>,
    ) -> Result<Self, std::io::Error> {
        prepare_socket_path(&path)?;
        let listener = UnixListener::bind(&path)?;
        // The temp-directory fallback lives in a world-writable place; keep other users out.
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));

        let running = Arc::new(AtomicBool::new(true));
        let accept_running = running.clone();
        let handle = thread::Builder::new()
            .name("stepmurmur-ipc".to_owned())
            .spawn(move || accept_clients(listener, &accept_running, &*on_command))?;
        Ok(Self { path, running, thread: Some(handle) })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for SingleInstanceServer {
    fn drop(&mut self) {
        self.running.store(false, Ordering::SeqCst);
        // A blocking accept only returns on a connection, so wake it with one before joining.
        let woken = UnixStream::connect(&self.path).is_ok();
        if let Some(thread) = self.thread.take() {
            if woken {
                let _ = thread.join();
            }
        }
        let _ = std::fs::remove_file(&self.path);
    }
}

fn prepare_socket_path(path: &Path) -> std::io::Result<()> {
    if !path.exists() {
        return Ok(());
    }
    if UnixStream::connect(path).is_ok() {
        return Err(std::io::Error::other(format!(
            "another instance is already listening on {}",
            path.display()
        )));
    }
    std::fs::remove_file(path)
}

fn accept_clients(listener: UnixListener, running: &AtomicBool, on_command: &(dyn Fn(IpcCommand) + Send + Sync)) {
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                if !running.load(Ordering::SeqCst) {
                    break;
                }
                serve_client(stream, on_command);
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
}

fn serve_client(stream: UnixStream, on_command: &(dyn Fn(IpcCommand) + Send + Sync)) {
    let _ = stream.set_read_timeout(Some(CLIENT_READ_TIMEOUT));
    let mut reader = BufReader::new(stream);
    let mut line = Vec::new();
    loop {
        line.clear();
        match reader.read_until(b'\n', &mut line) {
            Ok(0) => break,
            Ok(_) => {
                let text = String::from_utf8_lossy(&line);
                let text = text.trim();
                if text.is_empty() {
                    continue;
                }
                if let Ok(command) = serde_json::from_str::<IpcCommand>(text) {
                    on_command(command);
                }
            }
            // A client that connects and stalls must not hold the accept loop.
            Err(_) => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::test_support::TempDir;
    use std::sync::mpsc;

    #[test]
    fn commands_round_trip_over_the_socket() {
        let dir = TempDir::new("ipc");
        let path = dir.join(SOCKET_FILE_NAME);
        let (sender, receiver) = mpsc::channel();
        let server = SingleInstanceServer::bind(
            path.clone(),
            Arc::new(move |command| {
                let _ = sender.send(command);
            }),
        )
        .expect("bind the single-instance socket");
        assert_eq!(server.path(), path);

        assert!(send_command_to(&path, &IpcCommand::Activate));
        assert_eq!(receiver.recv_timeout(Duration::from_secs(2)), Ok(IpcCommand::Activate));

        assert!(send_command_to(&path, &IpcCommand::HidePill));
        assert_eq!(receiver.recv_timeout(Duration::from_secs(2)), Ok(IpcCommand::HidePill));

        drop(server);
        assert!(!path.exists(), "drop removes the socket file");
        assert!(!send_command_to(&path, &IpcCommand::Activate));
    }

    #[test]
    fn binding_over_a_live_socket_is_refused() {
        let dir = TempDir::new("ipc-live");
        let path = dir.join(SOCKET_FILE_NAME);
        let server = SingleInstanceServer::bind(path.clone(), Arc::new(|_| {})).expect("bind");
        let second = SingleInstanceServer::bind(path.clone(), Arc::new(|_| {}));
        assert!(second.is_err(), "a second instance must not steal the socket");
        drop(server);
    }

    #[test]
    fn a_stale_socket_file_is_replaced() {
        let dir = TempDir::new("ipc-stale");
        let path = dir.join(SOCKET_FILE_NAME);
        // A bound listener that is then dropped leaves the file behind only if removal failed;
        // create one by hand to model a crashed instance.
        std::fs::write(&path, b"stale").expect("write stale socket file");
        let server = SingleInstanceServer::bind(path.clone(), Arc::new(|_| {})).expect("replace the stale file");
        assert!(send_command_to(&path, &IpcCommand::Activate));
        drop(server);
    }

    #[test]
    fn socket_path_uses_the_stepmurmur_name() {
        assert_eq!(socket_path().file_name().and_then(|name| name.to_str()), Some(SOCKET_FILE_NAME));
    }

    #[test]
    fn wire_format_is_a_newline_delimited_name() {
        assert_eq!(serde_json::to_string(&IpcCommand::ToggleDictation).unwrap(), "\"toggle_dictation\"");
        assert_eq!(
            serde_json::from_str::<IpcCommand>("\"start_voice_edit\"").unwrap(),
            IpcCommand::StartVoiceEdit
        );
        assert!(serde_json::from_str::<IpcCommand>("\"unknown\"").is_err());
    }
}
