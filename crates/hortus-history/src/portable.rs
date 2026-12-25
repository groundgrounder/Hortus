//! 非 macOS 的完整复制路径：保留字节、类型、权限与修改时间。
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
    _force_copy: bool,
    _cloned: &mut u64,
    copied: &mut u64,
) -> io::Result<()> {
    let mut from = crate::digest::open_read(source)?;
    if !from.metadata()?.is_file() {
        return Err(io::Error::other("history.unsupported_entry"));
    }
    let mut to = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(destination)?;
    io::copy(&mut from, &mut to)?;
    to.sync_all()?;
    drop(to);
    apply_file_metadata(source, destination)?;
    *copied += 1;
    Ok(())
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
    directory.set_times(
        fs::FileTimes::new()
            .set_accessed(modified_time(&metadata, true))
            .set_modified(modified_time(&metadata, false)),
    )?;
    directory.set_permissions(fs::Permissions::from_mode(
        std::os::unix::fs::MetadataExt::mode(&metadata) & 0o7777,
    ))?;
    directory.sync_all()?;
    Ok(())
}

fn apply_file_metadata(source: &Path, destination: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(source)?;
    // futimens 只需要已打开的 fd；只读文件不能先以写模式打开。
    let file = crate::digest::open_read(destination)?;
    file.set_times(
        fs::FileTimes::new()
            .set_accessed(modified_time(&metadata, true))
            .set_modified(modified_time(&metadata, false)),
    )?;
    file.set_permissions(fs::Permissions::from_mode(
        std::os::unix::fs::MetadataExt::mode(&metadata) & 0o7777,
    ))?;
    file.sync_all()?;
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
