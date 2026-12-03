//! Bounded subprocess helpers shared by the platform boundary.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

/// How long to wait for a child's stdout to drain after it has exited.
const STDOUT_DRAIN_TIMEOUT: Duration = Duration::from_secs(1);

/// How often a bounded wait polls the child before giving up.
const WAIT_POLL: Duration = Duration::from_millis(5);

/// Resolves `program` against `paths` (`PATH`-style directories) to its first executable match.
pub(crate) fn which_in(program: &str, paths: &[PathBuf]) -> Option<PathBuf> {
    paths.iter().map(|directory| directory.join(program)).find(|candidate| is_executable(candidate))
}

/// Resolves `program` against this process's `PATH`.
pub(crate) fn which(program: &str) -> Option<PathBuf> {
    let paths: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|value| std::env::split_paths(&value).collect())
        .unwrap_or_default();
    which_in(program, &paths)
}

fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;

    std::fs::metadata(path)
        .map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

/// Runs `command` and returns its stdout when it exits successfully within `timeout`.
///
/// On timeout the child is killed and reaped, so callers never leak a process.
pub(crate) fn run_capture(command: &mut Command, timeout: Duration) -> Option<Vec<u8>> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;

    let (sender, receiver) = mpsc::channel();
    // Drain the pipe on its own thread: a child that writes more than the pipe buffer while we
    // poll `try_wait` would otherwise block forever and burn the whole timeout.
    thread::spawn(move || {
        let mut buffer = Vec::new();
        let _ = stdout.read_to_end(&mut buffer);
        let _ = sender.send(buffer);
    });

    let status = wait_bounded(&mut child, timeout)?;
    let buffer = receiver.recv_timeout(STDOUT_DRAIN_TIMEOUT).ok()?;
    status.success().then_some(buffer)
}

/// Waits for `child` to exit, killing and reaping it when `timeout` elapses.
pub(crate) fn wait_bounded(child: &mut Child, timeout: Duration) -> Option<ExitStatus> {
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) => {}
            Err(_) => return None,
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        thread::sleep(WAIT_POLL);
    }
}

/// The process's numeric user ID, read from the owner of `/proc/self` so the platform layer needs
/// no libc bindings.
pub(crate) fn current_uid() -> u32 {
    use std::os::unix::fs::MetadataExt;

    std::fs::metadata("/proc/self").map(|meta| meta.uid()).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::test_support::TempDir;

    fn make_executable(path: &Path) {
        use std::os::unix::fs::PermissionsExt;

        std::fs::write(path, b"#!/bin/sh\nexit 0\n").expect("write script");
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    }

    #[test]
    fn which_in_requires_the_executable_bit() {
        let dir = TempDir::new("which");
        let script = dir.join("tool");
        std::fs::write(&script, b"data").expect("write plain file");

        assert!(which_in("tool", std::slice::from_ref(&dir.path().to_path_buf())).is_none());

        make_executable(&script);
        assert_eq!(which_in("tool", &[dir.path().to_path_buf()]), Some(script));
    }

    #[test]
    fn which_in_prefers_the_first_hit() {
        let first = TempDir::new("which-first");
        let second = TempDir::new("which-second");
        make_executable(&second.join("tool"));
        make_executable(&first.join("tool"));

        assert_eq!(
            which_in("tool", &[first.path().to_path_buf(), second.path().to_path_buf()]),
            Some(first.join("tool"))
        );
        assert_eq!(which_in("absent", &[first.path().to_path_buf()]), None);
    }
}
