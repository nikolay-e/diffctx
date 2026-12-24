//! The places a user's searches share for their lookups. Each runs the engine, so a
//! dozen at once wait for one another's CPU and hold a dozen graphs in memory.

#![allow(unsafe_code)]

use std::fs::{File, OpenOptions};
use std::io;
use std::path::Path;

use super::{Silence, cache_root};

/// Lookups of one user that run at once.
const PLACES: usize = 2;

/// One place, or none kept where the cache cannot hold a lock: the limit is a courtesy
/// between lookups, never a reason to lose one. The system frees it with the process.
pub(super) fn take() -> Result<Option<File>, Silence> {
    let Some(dir) = cache_root().map(|root| root.join("lookups")) else {
        return Ok(None);
    };
    if std::fs::create_dir_all(&dir).is_err() {
        return Ok(None);
    }
    for place in 0..PLACES {
        match lock(&dir.join(place.to_string())) {
            Ok(file) => return Ok(Some(file)),
            Err(error) if is_taken(&error) => {}
            Err(_) => return Ok(None),
        }
    }
    Err("busy")
}

#[cfg(unix)]
fn lock(path: &Path) -> io::Result<File> {
    use std::os::fd::AsRawFd;
    let file = OpenOptions::new().create(true).append(true).open(path)?;
    match unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } {
        0 => Ok(file),
        _ => Err(io::Error::last_os_error()),
    }
}

#[cfg(unix)]
fn is_taken(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::WouldBlock
}

#[cfg(windows)]
fn lock(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    OpenOptions::new()
        .create(true)
        .append(true)
        .share_mode(0)
        .open(path)
}

/// `ERROR_SHARING_VIOLATION`: another process has the file open.
#[cfg(windows)]
fn is_taken(error: &io::Error) -> bool {
    error.raw_os_error() == Some(32)
}
