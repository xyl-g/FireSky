//! Bounded inter-process advisory locks, compatible with Python's flock.
use fs2::FileExt;
use std::fs::{File, OpenOptions};
use std::path::Path;
use std::time::{Duration, Instant};

pub struct Lock(File);

#[cfg(unix)]
fn same_live_inode(file: &File, path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(locked_meta) = file.metadata() else {
        return false;
    };
    let Ok(path_meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    locked_meta.is_file()
        && path_meta.file_type().is_file()
        && locked_meta.dev() == path_meta.dev()
        && locked_meta.ino() == path_meta.ino()
}

#[cfg(not(unix))]
fn same_live_inode(file: &File, path: &Path) -> bool {
    file.metadata().is_ok_and(|m| m.is_file())
        && std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_file())
}

fn open_lock_file(path: &Path) -> Result<File, String> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path).map_err(|e| format!("cache lock: {e}"))?;
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("cache lock must be a regular file".into());
    }
    Ok(file)
}

impl Lock {
    pub fn acquire(path: &Path, seconds: f64) -> Result<Self, String> {
        Self::acquire_checked(path, seconds, || Ok(()))
    }

    pub(crate) fn acquire_checked(
        path: &Path,
        seconds: f64,
        check: impl Fn() -> Result<(), String>,
    ) -> Result<Self, String> {
        check()?;
        if !seconds.is_finite() || !(0.0..=3600.0).contains(&seconds) {
            return Err("cache lock timeout must be within 0..3600 seconds".into());
        }
        let mut file = open_lock_file(path)?;
        let deadline = Instant::now() + Duration::from_secs_f64(seconds);
        loop {
            check()?;
            match file.try_lock_exclusive() {
                Ok(()) => {
                    // Guard against acquiring a flock on an unlinked/replaced inode.
                    if !same_live_inode(&file, path) {
                        let _ = FileExt::unlock(&file);
                        if Instant::now() >= deadline {
                            return Err("GFS cache lock timed out".into());
                        }
                        file = open_lock_file(path)?;
                        continue;
                    }
                    let lock = Self(file);
                    check()?;
                    return Ok(lock);
                }
                Err(error)
                    if error.raw_os_error() == fs2::lock_contended_error().raw_os_error() =>
                {
                    if Instant::now() >= deadline {
                        return Err("GFS cache lock timed out".into());
                    }
                    std::thread::sleep(
                        Duration::from_millis(50)
                            .min(deadline.saturating_duration_since(Instant::now())),
                    );
                }
                Err(error) => return Err(format!("cache lock: {error}")),
            }
        }
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = FileExt::unlock(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn rejects_symlinks_fifos_and_reacquires_after_unlink_race() {
        use std::ffi::CString;
        use std::os::unix::fs::{MetadataExt, PermissionsExt};

        let dir = tempfile::tempdir().unwrap();
        let lock_path = dir.path().join("cache.lock");
        let first = Lock::acquire(&lock_path, 1.0).unwrap();
        let mode = std::fs::symlink_metadata(&lock_path)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
        assert!(Lock::acquire(&lock_path, 0.0).is_err());

        // Simulate unlink while `first` still holds the old inode: a new locker
        // opening and locking `lock_path` must lock the live path inode, and keeping
        // `first` open ensures the filesystem cannot recycle `old_ino` to `second`.
        let old_ino = std::fs::symlink_metadata(&lock_path).unwrap().ino();
        std::fs::remove_file(&lock_path).unwrap();
        let second = Lock::acquire(&lock_path, 1.0).unwrap();
        let new_ino = std::fs::symlink_metadata(&lock_path).unwrap().ino();
        assert_ne!(old_ino, new_ino);
        assert!(!same_live_inode(&first.0, &lock_path));
        assert!(same_live_inode(&second.0, &lock_path));
        assert!(Lock::acquire(&lock_path, 0.0).is_err());
        drop(first);
        drop(second);

        let real = dir.path().join("real.lock");
        std::fs::write(&real, b"").unwrap();
        let link = dir.path().join("symlink.lock");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(Lock::acquire(&link, 0.5).is_err());

        let fifo = dir.path().join("fifo.lock");
        let c_fifo = CString::new(fifo.to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(c_fifo.as_ptr(), 0o600) }, 0);
        assert!(Lock::acquire(&fifo, 0.5).is_err());
    }
}
