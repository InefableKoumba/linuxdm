use crate::error::{LinuxDmError, Result};
use crate::models::ChecksumType;
use md5::Md5;
use sha1::Sha1;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

/// Compute the lowercase hex digest of a file on a blocking thread.
pub async fn compute_file_checksum(path: &Path, algo: ChecksumType) -> Result<String> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || compute_file_checksum_sync(&path, algo))
        .await
        .map_err(|e| LinuxDmError::Internal(format!("Checksum worker panicked: {e}")))?
}

pub fn compute_file_checksum_sync(path: &Path, algo: ChecksumType) -> Result<String> {
    let file = File::open(path)?;
    let mut reader = BufReader::with_capacity(256 * 1024, file);
    let mut buf = [0u8; 64 * 1024];

    match algo {
        ChecksumType::Md5 => {
            let mut hasher = Md5::new();
            loop {
                let n = reader.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                hasher.update(&buf[..n]);
            }
            Ok(hex::encode(hasher.finalize()))
        }
        ChecksumType::Sha1 => {
            let mut hasher = Sha1::new();
            loop {
                let n = reader.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                hasher.update(&buf[..n]);
            }
            Ok(hex::encode(hasher.finalize()))
        }
        ChecksumType::Sha256 => {
            let mut hasher = Sha256::new();
            loop {
                let n = reader.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                hasher.update(&buf[..n]);
            }
            Ok(hex::encode(hasher.finalize()))
        }
    }
}

/// Verify a file against an expected hex digest (case-insensitive).
pub async fn verify_file_checksum(
    path: &Path,
    algo: ChecksumType,
    expected: &str,
) -> Result<()> {
    let expected_norm = expected.trim().to_ascii_lowercase();
    let actual = compute_file_checksum(path, algo).await?;
    if actual != expected_norm {
        return Err(LinuxDmError::ChecksumMismatch {
            algorithm: algo.as_str().to_string(),
            expected: expected_norm,
            actual,
        });
    }
    Ok(())
}
