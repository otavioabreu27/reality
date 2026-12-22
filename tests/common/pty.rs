//! Minimal Unix pseudo-terminal helper for CLI-seam interactive prompt tests.
//!
//! The child process runs with stdin/stdout/stderr attached to a real PTY slave so
//! `is_terminal()` checks behave exactly as they do in an interactive terminal. Reads from
//! the master side are bounded by a timeout and the child is killed on expiry, so tests never
//! hang on an unexpected prompt.

#![cfg(unix)]

use std::ffi::CStr;
use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd};
use std::process::{Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

pub struct PtyOutput {
    pub status: ExitStatus,
    pub output: String,
}

impl PtyOutput {
    pub fn success(&self) -> bool {
        self.status.success()
    }
}

fn open_pty_pair() -> io::Result<(File, File)> {
    unsafe {
        let master_fd = libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY);
        if master_fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let master = File::from_raw_fd(master_fd);
        if libc::grantpt(master_fd) != 0 || libc::unlockpt(master_fd) != 0 {
            return Err(io::Error::last_os_error());
        }
        let name_ptr = libc::ptsname(master_fd);
        if name_ptr.is_null() {
            return Err(io::Error::last_os_error());
        }
        let name = CStr::from_ptr(name_ptr).to_owned();
        let slave_fd = libc::open(name.as_ptr(), libc::O_RDWR | libc::O_NOCTTY);
        if slave_fd < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok((master, File::from_raw_fd(slave_fd)))
    }
}

/// Run `command` attached to a fresh PTY, write `input`, and collect combined output until
/// the child exits or `timeout` elapses.
pub fn run_in_pty(mut command: Command, input: &str, timeout: Duration) -> PtyOutput {
    let (master, slave) = open_pty_pair().expect("open pseudo-terminal");
    let mut child = {
        let mut attempts = 0;
        loop {
            command
                .stdin(Stdio::from(
                    slave.try_clone().expect("clone PTY slave for stdin"),
                ))
                .stdout(Stdio::from(
                    slave.try_clone().expect("clone PTY slave for stdout"),
                ))
                .stderr(Stdio::from(
                    slave.try_clone().expect("clone PTY slave for stderr"),
                ));
            match command.spawn() {
                Ok(child) => break child,
                // Parallel tests copy/replace binaries; another thread's fork can briefly
                // keep a write descriptor open until its exec closes it.
                Err(err) if err.raw_os_error() == Some(libc::ETXTBSY) && attempts < 50 => {
                    attempts += 1;
                    thread::sleep(Duration::from_millis(5));
                }
                Err(err) => panic!("spawn rlt in PTY: {err:?}"),
            }
        }
    };
    // Drop the command so the parent's copies of the PTY slave descriptors are closed;
    // otherwise the master never observes EOF after the child exits.
    drop(command);
    drop(slave);
    let master_fd = master.as_raw_fd();

    // Write the answer immediately; the PTY line discipline buffers it until the child reads.
    let bytes = input.as_bytes();
    let mut written = 0;
    while written < bytes.len() {
        let result = unsafe {
            libc::write(
                master_fd,
                bytes[written..].as_ptr() as *const libc::c_void,
                bytes.len() - written,
            )
        };
        if result > 0 {
            written += result as usize;
        } else {
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            // The child may have exited before reading; keep collecting its output.
            break;
        }
    }

    let deadline = Instant::now() + timeout;
    let mut output = Vec::new();
    let mut status: Option<ExitStatus> = None;
    loop {
        if status.is_none() {
            status = child.try_wait().expect("poll PTY child");
        }
        let mut poll_fd = libc::pollfd {
            fd: master_fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let wait_ms = if status.is_some() { 25 } else { 100 };
        let ready = unsafe { libc::poll(&mut poll_fd, 1, wait_ms) };
        if ready > 0 && (poll_fd.revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR)) != 0 {
            let mut buffer = [0u8; 4096];
            let read = unsafe {
                libc::read(
                    master_fd,
                    buffer.as_mut_ptr() as *mut libc::c_void,
                    buffer.len(),
                )
            };
            if read > 0 {
                output.extend_from_slice(&buffer[..read as usize]);
                continue;
            }
            if read == 0 {
                if status.is_some() {
                    break;
                }
                continue;
            }
            let err = io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::EIO) || err.kind() == io::ErrorKind::Interrupted {
                if status.is_some() {
                    break;
                }
                continue;
            }
            if err.kind() == io::ErrorKind::WouldBlock {
                continue;
            }
            panic!("failed reading PTY output: {err}");
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!(
                "timed out after {:?} waiting for PTY command; output:\n{}",
                timeout,
                String::from_utf8_lossy(&output)
            );
        }
    }

    let status = status.unwrap_or_else(|| child.wait().expect("wait PTY child"));
    PtyOutput {
        status,
        output: String::from_utf8_lossy(&output).into_owned(),
    }
}
