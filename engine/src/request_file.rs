//! Bounded JSON request snapshots, shared by offline preparation workflows.
use crate::tensor_bundle::SourceIdentity;
use serde::de::DeserializeOwned;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::Path;

pub fn read<T: DeserializeOwned>(path: &Path, limit: u64) -> Result<(T, SourceIdentity), String> {
    if !std::fs::symlink_metadata(path)
        .map_err(|e| e.to_string())?
        .file_type()
        .is_file()
    {
        return Err("request must be a regular file, not a symlink".into());
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path).map_err(|e| e.to_string())?;
    let metadata = file.metadata().map_err(|e| e.to_string())?;
    if !metadata.is_file() || metadata.len() > limit {
        return Err(format!(
            "request exceeds {limit} bytes or is not a regular file"
        ));
    }
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > limit {
        return Err(format!("request exceeds {limit} bytes"));
    }
    let source = SourceIdentity {
        bytes: bytes.len() as u64,
        sha256: Sha256::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect(),
    };
    Ok((
        serde_json::from_slice(&bytes).map_err(|e| e.to_string())?,
        source,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn enforces_byte_limit_and_returns_sha256_identity() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("request.json");
        std::fs::write(&path, br#"{"ok":true}"#).unwrap();
        let (val, id): (Value, _) = read(&path, 64).unwrap();
        assert_eq!(val["ok"], true);
        assert_eq!(id.bytes, 11);
        assert!(read::<Value>(&path, 4).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlinks_and_fifos_without_blocking() {
        use std::ffi::CString;
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real.json");
        std::fs::write(&real, br#"{"ok":true}"#).unwrap();
        let link = dir.path().join("link.json");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(read::<Value>(&link, 64).is_err());

        let fifo = dir.path().join("pipe.json");
        let c_fifo = CString::new(fifo.to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(c_fifo.as_ptr(), 0o600) }, 0);
        assert!(read::<Value>(&fifo, 64).is_err());
    }
}
