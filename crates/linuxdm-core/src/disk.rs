use crate::error::{LinuxDmError, Result};
use std::ffi::CString;
use std::fs::{self, File, OpenOptions};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::io::AsRawFd;
use std::path::Path;

/// Return available free bytes on the filesystem hosting `dir` (ENG-17).
pub fn available_disk_space(dir: &Path) -> Result<u64> {
    // Walk up until we find an existing ancestor directory so statvfs succeeds
    // even if the target subdirectory hasn't been created yet.
    let mut probe = dir;
    while !probe.exists() {
        if let Some(parent) = probe.parent() {
            probe = parent;
        } else {
            break;
        }
    }

    let c_path = CString::new(probe.as_os_str().as_bytes())
        .map_err(|_| LinuxDmError::Internal("Invalid path containing NUL".into()))?;

    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::statvfs(c_path.as_ptr(), &mut stat) };
    if rc != 0 {
        return Err(LinuxDmError::Io(std::io::Error::last_os_error()));
    }

    // f_bavail = blocks available to unprivileged users; f_frsize = fundamental block size
    let block_size = if stat.f_frsize > 0 {
        stat.f_frsize as u64
    } else {
        stat.f_bsize as u64
    };
    Ok((stat.f_bavail as u64).saturating_mul(block_size))
}

/// Verify that `save_dir` has at least `required_bytes` (+ 4 MiB safety margin) free.
pub fn ensure_disk_space(save_dir: &Path, required_bytes: u64) -> Result<()> {
    let available = available_disk_space(save_dir)?;
    let safety_margin = 4 * 1024 * 1024;
    let needed = required_bytes.saturating_add(safety_margin);
    if available < needed {
        return Err(LinuxDmError::InsufficientDiskSpace {
            required: required_bytes,
            available,
        });
    }
    Ok(())
}

/// Open or create a `.part` file and preallocate `total_size` bytes if known (ENG-05).
/// Uses Linux `fallocate(2)` when supported and falls back cleanly to `set_len`.
pub fn open_and_preallocate_part_file(part_path: &Path, total_size: Option<u64>) -> Result<File> {
    if let Some(parent) = part_path.parent() {
        fs::create_dir_all(parent)?;
    }

    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .open(part_path)?;

    if let Some(size) = total_size {
        if size > 0 {
            let current_len = file.metadata()?.len();
            if current_len < size {
                #[cfg(target_os = "linux")]
                {
                    let fd = file.as_raw_fd();
                    let rc = unsafe { libc::fallocate(fd, 0, 0, size as libc::off_t) };
                    if rc != 0 {
                        let err = std::io::Error::last_os_error();
                        if err.raw_os_error() == Some(libc::ENOSPC) {
                            return Err(LinuxDmError::DiskFull);
                        }
                        // Fallback for filesystems without fallocate (e.g., FUSE/FAT/tmpfs quirks)
                        file.set_len(size).map_err(|e| {
                            if e.raw_os_error() == Some(libc::ENOSPC) {
                                LinuxDmError::DiskFull
                            } else {
                                LinuxDmError::Io(e)
                            }
                        })?;
                    }
                }
                #[cfg(not(target_os = "linux"))]
                {
                    file.set_len(size)?;
                }
            }
        }
    }

    Ok(file)
}

/// Atomically rename `.part` to final destination after syncing to disk (NFR-R1).
pub fn finalize_part_file(file: File, part_path: &Path, dest_path: &Path) -> Result<()> {
    file.sync_all()?;
    drop(file);
    fs::rename(part_path, dest_path)?;
    Ok(())
}
