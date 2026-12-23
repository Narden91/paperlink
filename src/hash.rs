//! Streaming SHA-256 hashing and atomic file writes.

use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use sha2::{Digest, Sha256};

use crate::error::{PaperlinkError, Result};

const BUF_SIZE: usize = 64 * 1024;
static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Compute the lowercase hex SHA-256 digest and byte length of `path` using a
/// fixed 64 KiB streaming buffer.
pub fn sha256_file(path: &Path) -> Result<(String, u64)> {
    let file = File::open(path).map_err(|e| PaperlinkError::io(path, e))?;
    let mut reader = BufReader::with_capacity(BUF_SIZE, file);
    let mut hasher = Sha256::new();
    let mut buf = [0u8; BUF_SIZE];
    let mut total_bytes: u64 = 0;

    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|e| PaperlinkError::io(path, e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total_bytes += n as u64;
    }

    let digest = hasher.finalize();
    Ok((hex_encode(&digest), total_bytes))
}

/// Compute the lowercase hex SHA-256 digest of an in-memory byte slice.
#[must_use]
pub fn sha256_bytes(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    hex_encode(&digest)
}

/// Write `bytes` to `dest` atomically via a temporary file in the same directory.
pub fn atomic_write_bytes(dest: &Path, bytes: &[u8]) -> Result<()> {
    ensure_parent_dir(dest)?;
    let tmp_path = temp_path_for(dest);

    let write_res = (|| -> io::Result<()> {
        let file = File::create(&tmp_path)?;
        let mut writer = BufWriter::with_capacity(BUF_SIZE, file);
        writer.write_all(bytes)?;
        writer.flush()?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(PaperlinkError::io(&tmp_path, err));
    }

    replace_file(&tmp_path, dest)
}

/// Stream-copy `src` to `dest` atomically via a temporary file in `dest`'s directory.
pub fn atomic_copy_file(src: &Path, dest: &Path) -> Result<u64> {
    ensure_parent_dir(dest)?;
    let tmp_path = temp_path_for(dest);

    let copy_res = (|| -> Result<u64> {
        let src_file = File::open(src).map_err(|e| PaperlinkError::io(src, e))?;
        let mut reader = BufReader::with_capacity(BUF_SIZE, src_file);

        let dst_file = File::create(&tmp_path).map_err(|e| PaperlinkError::io(&tmp_path, e))?;
        let mut writer = BufWriter::with_capacity(BUF_SIZE, dst_file);

        let mut buf = [0u8; BUF_SIZE];
        let mut total: u64 = 0;
        loop {
            let n = reader
                .read(&mut buf)
                .map_err(|e| PaperlinkError::io(src, e))?;
            if n == 0 {
                break;
            }
            writer
                .write_all(&buf[..n])
                .map_err(|e| PaperlinkError::io(&tmp_path, e))?;
            total += n as u64;
        }
        writer
            .flush()
            .map_err(|e| PaperlinkError::io(&tmp_path, e))?;
        Ok(total)
    })();

    let total = match copy_res {
        Ok(n) => n,
        Err(err) => {
            let _ = fs::remove_file(&tmp_path);
            return Err(err);
        }
    };

    replace_file(&tmp_path, dest)?;
    Ok(total)
}

fn ensure_parent_dir(dest: &Path) -> Result<()> {
    if let Some(parent) = dest.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| PaperlinkError::io(parent, e))?;
        }
    }
    Ok(())
}

fn temp_path_for(dest: &Path) -> PathBuf {
    let pid = std::process::id();
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let file_name = dest
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_owned());
    let tmp_name = format!("{file_name}.paperlink.tmp.{pid}.{seq}");
    match dest.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(tmp_name),
        _ => PathBuf::from(tmp_name),
    }
}

fn replace_file(tmp_path: &Path, dest: &Path) -> Result<()> {
    match fs::rename(tmp_path, dest) {
        Ok(()) => Ok(()),
        Err(first_err) => {
            // Windows `MoveFile` fails when the target exists; remove and retry cleanly.
            if cfg!(windows) && dest.exists() {
                if let Err(remove_err) = fs::remove_file(dest) {
                    let _ = fs::remove_file(tmp_path);
                    return Err(PaperlinkError::io(dest, remove_err));
                }
                if let Err(retry_err) = fs::rename(tmp_path, dest) {
                    let _ = fs::remove_file(tmp_path);
                    return Err(PaperlinkError::io(dest, retry_err));
                }
                return Ok(());
            }
            let _ = fs::remove_file(tmp_path);
            Err(PaperlinkError::io(dest, first_err))
        }
    }
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn hashes_empty_and_known_vectors() {
        assert_eq!(
            sha256_bytes(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_bytes(b"test"),
            "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08"
        );
    }

    #[test]
    fn atomic_write_replaces_existing_file_without_leaving_temp() {
        let dir = TempDir::new().unwrap();
        let target = dir.path().join("nested").join("output.txt");

        atomic_write_bytes(&target, b"first").unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"first");

        atomic_write_bytes(&target, b"second").unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"second");

        let (digest, len) = sha256_file(&target).unwrap();
        assert_eq!(len, 6);
        assert_eq!(digest, sha256_bytes(b"second"));

        let entries: Vec<_> = fs::read_dir(target.parent().unwrap())
            .unwrap()
            .collect::<std::result::Result<_, _>>()
            .unwrap();
        assert_eq!(entries.len(), 1);
    }

    #[test]
    fn atomic_copy_streams_large_file() {
        let dir = TempDir::new().unwrap();
        let src = dir.path().join("src.bin");
        let dst = dir.path().join("dst.bin");

        let data = vec![0xABu8; 200_000];
        fs::write(&src, &data).unwrap();

        let copied = atomic_copy_file(&src, &dst).unwrap();
        assert_eq!(copied, 200_000);
        assert_eq!(sha256_file(&src).unwrap(), sha256_file(&dst).unwrap());
    }
}
