use crate::error::{is_disk_full_io, LinuxDmError, Result};
use std::fs::{self, File, OpenOptions};
#[cfg(target_os = "linux")]
use std::os::unix::io::AsRawFd;
use std::path::Path;

/// Return available free bytes on the filesystem hosting `dir` (ENG-17).
pub fn available_disk_space(dir: &Path) -> Result<u64> {
    // Walk up until we find an existing ancestor directory so the OS free-space query succeeds
    // even if the target subdirectory hasn't been created yet.
    let mut probe = dir;
    while !probe.exists() {
        if let Some(parent) = probe.parent() {
            probe = parent;
        } else {
            break;
        }
    }

    #[cfg(unix)]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;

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

    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

        let wide: Vec<u16> = probe
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let mut free_bytes_available: u64 = 0;
        let ok = unsafe {
            GetDiskFreeSpaceExW(
                wide.as_ptr(),
                &mut free_bytes_available,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(LinuxDmError::Io(std::io::Error::last_os_error()));
        }
        Ok(free_bytes_available)
    }

    #[cfg(not(any(unix, windows)))]
    {
        let _ = probe;
        Ok(u64::MAX)
    }
}

/// Positional write of the full buffer at `offset` without mutating a shared seek cursor (ENG-05).
pub fn write_all_at(file: &File, buf: &[u8], offset: u64) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileExt;
        file.write_all_at(buf, offset)
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileExt;
        let mut written = 0usize;
        while written < buf.len() {
            let n = file.seek_write(&buf[written..], offset + written as u64)?;
            if n == 0 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::WriteZero,
                    "failed to write whole buffer at offset",
                ));
            }
            written += n;
        }
        Ok(())
    }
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
                        if is_disk_full_io(&err) {
                            return Err(LinuxDmError::DiskFull);
                        }
                        // Fallback for filesystems without fallocate (e.g., FUSE/FAT/tmpfs quirks)
                        file.set_len(size).map_err(|e| {
                            if is_disk_full_io(&e) {
                                LinuxDmError::DiskFull
                            } else {
                                LinuxDmError::Io(e)
                            }
                        })?;
                    }
                }
                #[cfg(not(target_os = "linux"))]
                {
                    file.set_len(size).map_err(|e| {
                        if is_disk_full_io(&e) {
                            LinuxDmError::DiskFull
                        } else {
                            LinuxDmError::Io(e)
                        }
                    })?;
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
