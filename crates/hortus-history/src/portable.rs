//! 非 macOS 的完整复制路径：保留字节、类型、权限与修改时间。
//! Linux 优先尝试 `FICLONE` 瞬时写时复制，失败时回退流式拷贝，并在同一 fd 上
//! 设置时间戳与权限，避免每文件两次 `fsync` 与每目录 `fsync`。
use std::fs;
use std::io;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

pub(super) fn create_directory(path: &Path) -> io::Result<()> {
    fs::DirBuilder::new().create(path)
}

pub(super) fn copy_file(
    source: &Path,
    destination: &Path,
    force_copy: bool,
    cloned: &mut u64,
    copied: &mut u64,
) -> io::Result<()> {
    let mut from = crate::digest::open_read(source)?;
    let metadata = from.metadata()?;
    if !metadata.is_file() {
        return Err(io::Error::other("history.unsupported_entry"));
    }
    let mut to = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(destination)?;
    let used_clone = if !force_copy {
        #[cfg(target_os = "linux")]
        {
            try_ficlone(&from, &to).is_ok()
        }
        #[cfg(not(target_os = "linux"))]
        {
            false
        }
    } else {
        false
    };
    if used_clone {
        *cloned += 1;
    } else {
        io::copy(&mut from, &mut to)?;
        *copied += 1;
    }
    // 在同一个已打开的 fd 上先设置时间戳再设置权限（避免只读模式阻断 futimens）。
    apply_metadata_to_fd(&metadata, &to)?;
    Ok(())
}

#[cfg(target_os = "linux")]
fn try_ficlone(from: &fs::File, to: &fs::File) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    // Linux _IOW(0x94, 9, int)
    const FICLONE: libc::Ioctl = 0x4004_9409;
    // Both file descriptors remain open for the duration of the synchronous ioctl call.
    let rc = unsafe { libc::ioctl(to.as_raw_fd(), FICLONE, from.as_raw_fd()) };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

pub(super) fn copy_symlink(source: &Path, destination: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(fs::read_link(source)?, destination)
}

pub(super) fn apply_directory_metadata(source: &Path, destination: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(source)?;
    let directory = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(destination)?;
    apply_metadata_to_fd(&metadata, &directory)?;
    Ok(())
}

fn apply_metadata_to_fd(metadata: &fs::Metadata, file: &fs::File) -> io::Result<()> {
    file.set_times(
        fs::FileTimes::new()
            .set_accessed(modified_time(metadata, true))
            .set_modified(modified_time(metadata, false)),
    )?;
    file.set_permissions(fs::Permissions::from_mode(
        std::os::unix::fs::MetadataExt::mode(metadata) & 0o7777,
    ))?;
    Ok(())
}

fn modified_time(metadata: &fs::Metadata, accessed: bool) -> std::time::SystemTime {
    use std::os::unix::fs::MetadataExt;
    let (seconds, nanos) = if accessed {
        (metadata.atime(), metadata.atime_nsec())
    } else {
        (metadata.mtime(), metadata.mtime_nsec())
    };
    let nanos = nanos.clamp(0, 999_999_999) as u32;
    if seconds >= 0 {
        UNIX_EPOCH + Duration::new(seconds as u64, nanos)
    } else {
        // On Unix, tv_nsec is always a non-negative offset forward from tv_sec.
        UNIX_EPOCH - Duration::from_secs(seconds.unsigned_abs())
            + Duration::from_nanos(u64::from(nanos))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn negative_timestamp_adds_positive_nanos_offset() {
        let base = UNIX_EPOCH - Duration::from_secs(1) + Duration::from_nanos(250_000_000);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("old.md");
        fs::write(&path, b"x").unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(base))
            .unwrap();
        let meta = fs::symlink_metadata(&path).unwrap();
        assert_eq!(modified_time(&meta, false), base);
    }
}
