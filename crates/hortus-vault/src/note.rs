//! 笔记编码、内容基线和原子替换；临时文件由平台提供的同卷替换目录承载。
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};

#[cfg(target_os = "macos")]
#[path = "note_macos.rs"]
mod macos;

// 固定的 FNV-1a 64 位算法；恢复稿文件名不能随 Rust 工具链的 Hasher 实现改变。
fn fnv1a(bytes: impl IntoIterator<Item = u8>) -> u64 {
    bytes.into_iter().fold(0xcbf29ce484222325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
    })
}

#[derive(Clone, Debug)]
pub struct DiskVersion {
    pub bytes: Vec<u8>,
    fingerprint: u64,
}
impl DiskVersion {
    pub fn new(bytes: Vec<u8>) -> Self {
        Self {
            fingerprint: fnv1a(bytes.iter().copied()),
            bytes,
        }
    }
    pub fn matches(&self, other: &Self) -> bool {
        self.fingerprint == other.fingerprint && self.bytes == other.bytes
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Format {
    pub bom: bool,
    pub crlf: bool,
}
impl Format {
    pub fn decode(bytes: &[u8]) -> (Self, String, bool) {
        let bom = bytes.starts_with(&[0xef, 0xbb, 0xbf]);
        let content = &bytes[if bom { 3 } else { 0 }..];
        let (mut text, valid) = match std::str::from_utf8(content) {
            Ok(text) => (text.to_owned(), true),
            Err(_) => (String::from_utf8_lossy(content).into_owned(), false),
        };
        let (mut crlf_count, mut lf_count, mut first) = (0, 0, None);
        for (index, &byte) in content.iter().enumerate() {
            if byte == b'\n' {
                let crlf = index > 0 && content[index - 1] == b'\r';
                first.get_or_insert(crlf);
                if crlf { crlf_count += 1 } else { lf_count += 1 }
            }
        }
        let crlf = crlf_count > lf_count || (crlf_count == lf_count && first.unwrap_or(false));
        if crlf_count > 0 {
            text = text.replace("\r\n", "\n");
        }
        (Self { bom, crlf }, text, valid)
    }
    pub fn encode(&self, text: &str) -> Vec<u8> {
        let mut bytes = if self.bom {
            vec![0xef, 0xbb, 0xbf]
        } else {
            vec![]
        };
        let text = text.replace("\r\n", "\n");
        if self.crlf {
            bytes.extend(text.replace('\n', "\r\n").bytes());
        } else {
            bytes.extend(text.bytes());
        }
        bytes
    }
}

pub fn note_path(root: &Path, relative: &str) -> io::Result<PathBuf> {
    let relative = Path::new(relative);
    if relative.as_os_str().is_empty()
        || !relative
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
    {
        return Err(io::Error::other("note.invalid_path"));
    }
    let mut path = root.to_path_buf();
    for component in relative.components() {
        path.push(component);
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(io::Error::other("note.symlink"));
            }
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(path)
}

#[derive(Debug)]
pub struct StandaloneTarget {
    pub canonical_path: PathBuf,
    pub display_path: PathBuf,
    pub parent_dir: PathBuf,
    pub kind: crate::FileKind,
}

pub fn resolve_standalone_path(input: &Path) -> io::Result<StandaloneTarget> {
    fn missing(error: io::Error) -> io::Error {
        if error.kind() == io::ErrorKind::NotFound {
            io::Error::new(io::ErrorKind::NotFound, "document.missing")
        } else {
            error
        }
    }
    let display_path = std::path::absolute(input)?;
    let canonical_path = display_path.canonicalize().map_err(missing)?;
    let metadata = fs::metadata(&canonical_path).map_err(missing)?;
    if !metadata.is_file() {
        return Err(io::Error::other("document.not_file"));
    }
    let kind = crate::standalone_file_kind(&display_path)
        .or_else(|| crate::standalone_file_kind(&canonical_path))
        .ok_or_else(|| io::Error::other("document.unsupported_file"))?;
    if kind == crate::FileKind::PlainText && metadata.len() > crate::PLAIN_TEXT_MAX_BYTES {
        return Err(io::Error::other("vault.file_too_large"));
    }
    let parent_dir = canonical_path
        .parent()
        .ok_or_else(|| io::Error::other("note.missing_parent"))?
        .to_path_buf();
    Ok(StandaloneTarget {
        canonical_path,
        display_path,
        parent_dir,
        kind,
    })
}

pub fn read(path: &Path) -> io::Result<Option<DiskVersion>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(DiskVersion::new(bytes))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

#[cfg(unix)]
type FileId = (u64, u64);
#[cfg(not(unix))]
type FileId = ();

struct ReadNoFollow {
    version: DiskVersion,
    #[cfg(unix)]
    id: Option<FileId>,
}

fn read_nofollow(path: &Path) -> io::Result<Option<ReadNoFollow>> {
    use std::io::Read;
    let pre = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    if pre.file_type().is_symlink() {
        return Err(io::Error::other("note.symlink"));
    }
    if !pre.is_file() {
        return Err(io::Error::other("note.not_file"));
    }
    let mut opts = fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let mut file = match opts.open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        #[cfg(unix)]
        Err(e) if e.raw_os_error() == Some(libc::ELOOP) => {
            return Err(io::Error::other("note.symlink"));
        }
        Err(e) => return Err(e),
    };
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(io::Error::other("note.not_file"));
    }
    #[cfg(unix)]
    let id = {
        use std::os::unix::fs::MetadataExt;
        if meta.dev() != pre.dev() || meta.ino() != pre.ino() {
            return Err(io::Error::other("note.symlink"));
        }
        Some((meta.dev(), meta.ino()))
    };
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(Some(ReadNoFollow {
        version: DiskVersion::new(bytes),
        #[cfg(unix)]
        id,
    }))
}

fn verify_vault_dir_identity(vault: &Path, expected: Option<FileId>) -> io::Result<Option<FileId>> {
    let meta = fs::symlink_metadata(vault)?;
    if meta.file_type().is_symlink() {
        return Err(io::Error::other("vault.symlink_unsupported"));
    }
    if !meta.is_dir() {
        return Err(io::Error::other("vault.not_dir"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let id = (meta.dev(), meta.ino());
        if expected.is_some_and(|exp| exp != id) {
            return Err(io::Error::other("vault.root_changed"));
        }
        Ok(Some(id))
    }
    #[cfg(not(unix))]
    {
        let _ = expected;
        Ok(None)
    }
}

fn metadata_writable(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|m| {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            m.permissions().mode() & 0o222 != 0 && access_write(path)
        }
        #[cfg(not(unix))]
        {
            !m.permissions().readonly()
        }
    })
}

pub fn writable(path: &Path) -> bool {
    metadata_writable(path) && path.parent().is_some_and(metadata_writable)
}

/// 目标文件尚不存在时，能否在它所在的目录中新建文件。
pub fn writable_directory(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|m| m.is_dir()) && metadata_writable(path)
}

#[cfg(unix)]
fn access_write(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    unsafe extern "C" {
        fn access(path: *const std::ffi::c_char, mode: std::ffi::c_int) -> std::ffi::c_int;
    }
    let Ok(path) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // access 同时检查 ACL；指针在同步调用期间有效，W_OK 在 Unix 平台为 2。
    unsafe { access(path.as_ptr(), 2) == 0 }
}

pub fn same_version(a: Option<&DiskVersion>, b: Option<&DiskVersion>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.matches(b),
        (None, None) => true,
        _ => false,
    }
}

#[derive(Debug)]
pub enum WriteFailure {
    Changed,
    Missing,
    Io(io::Error),
}
impl From<io::Error> for WriteFailure {
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}

/// 写入完成后、替换前再核对基线。新路径用硬链接发布，避免覆盖同时创建的文件。
pub fn atomic_replace(
    path: &Path,
    bytes: &[u8],
    baseline: Option<&DiskVersion>,
    temporary: &Path,
    vault: &Path,
    permissions: Option<fs::Permissions>,
) -> Result<DiskVersion, WriteFailure> {
    let temporary = fs::canonicalize(temporary)?;
    let vault_id = verify_vault_dir_identity(vault, None)?;
    let vault = fs::canonicalize(vault)?;
    let _ = verify_vault_dir_identity(&vault, vault_id)?;
    let rel_components: Option<Vec<std::ffi::OsString>> =
        path.strip_prefix(&vault).ok().map(|rel| {
            rel.components()
                .map(|c| c.as_os_str().to_os_string())
                .collect()
        });
    if temporary.starts_with(&vault) && !volume_root_replacement(&temporary, &vault) {
        return Err(io::Error::other("note.temp_inside_vault").into());
    }
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("note.missing_parent"))?;
    let parent_meta = fs::metadata(parent)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        if parent_meta.dev() != fs::metadata(&temporary)?.dev() {
            return Err(io::Error::other("note.different_volume").into());
        }
        if parent_meta.permissions().mode() & 0o222 == 0 || !access_write(parent) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "note.directory_not_writable",
            )
            .into());
        }
    }
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(io::Error::other("note.symlink").into());
        }
        Ok(meta) if !meta.is_file() => {
            return Err(io::Error::other("note.not_file").into());
        }
        Ok(_) => {
            if !writable(path) {
                return Err(
                    io::Error::new(io::ErrorKind::PermissionDenied, "note.not_writable").into(),
                );
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    #[cfg(target_os = "android")]
    let shared_staging_allowed = android_cache_to_shared_vault(&temporary, &vault);
    let mut staged = tempfile::NamedTempFile::new_in(temporary)?;
    staged.write_all(bytes)?;
    #[cfg(any(target_os = "macos", target_os = "linux", target_os = "android"))]
    let source_file = if baseline.is_some() {
        use std::os::unix::fs::OpenOptionsExt;
        match fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)
        {
            Ok(source) => Some(source),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) if error.raw_os_error() == Some(libc::ELOOP) => {
                return Err(io::Error::other("note.symlink").into());
            }
            Err(error) => return Err(error.into()),
        }
    } else {
        None
    };
    #[cfg(target_os = "macos")]
    let mut cleanup = macos::StagingCleanup::new(staged.as_file());
    #[cfg(target_os = "macos")]
    let copied_metadata = if let Some(source) = source_file.as_ref() {
        macos::copy_metadata(source, staged.as_file())?;
        true
    } else {
        false
    };
    let effective_permissions = permissions.clone().or_else(|| {
        fs::symlink_metadata(path)
            .ok()
            .filter(|m| !m.file_type().is_symlink())
            .map(|m| m.permissions())
    });
    if let Some(target_permissions) = effective_permissions {
        // macOS 已连同 ACL 复制当前权限；仅在未复制元数据或调用方显式指定权限时 chmod。
        #[cfg(target_os = "macos")]
        if !copied_metadata || permissions.is_some() {
            staged.as_file().set_permissions(target_permissions)?;
        }
        #[cfg(not(target_os = "macos"))]
        staged.as_file().set_permissions(target_permissions)?;
    }
    #[cfg(any(target_os = "linux", target_os = "android"))]
    if let Some(source) = source_file.as_ref() {
        copy_access_acl(source, staged.as_file())?;
    }
    staged.as_file().sync_all()?;
    let _ = verify_vault_dir_identity(&vault, vault_id)?;
    if let Some(components) = rel_components.as_ref() {
        let mut cur = vault.clone();
        for comp in components {
            cur.push(comp);
            match fs::symlink_metadata(&cur) {
                Ok(meta) if meta.file_type().is_symlink() => {
                    return Err(io::Error::other("note.symlink").into());
                }
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
        }
    }
    let current = match read_nofollow(path)? {
        Some(found) => {
            #[cfg(all(
                unix,
                any(target_os = "macos", target_os = "linux", target_os = "android")
            ))]
            if let Some(source) = source_file.as_ref()
                && let Ok(src_meta) = source.metadata()
            {
                use std::os::unix::fs::MetadataExt;
                if found.id != Some((src_meta.dev(), src_meta.ino())) {
                    return Err(WriteFailure::Changed);
                }
            }
            Some(found.version)
        }
        None => None,
    };
    if !same_version(baseline, current.as_ref()) {
        return Err(if current.is_none() {
            WriteFailure::Missing
        } else {
            WriteFailure::Changed
        });
    }
    if baseline.is_some() {
        #[cfg(target_os = "android")]
        if let Err(error) = fs::rename(staged.path(), path) {
            // Android 的应用外部缓存和共享目录即使 st_dev 相同，也可能禁止跨区重命名。
            if error.kind() != io::ErrorKind::CrossesDevices || !shared_staging_allowed {
                return Err(error.into());
            }
            drop(staged);
            let replacement = tempfile::Builder::new()
                .prefix(".hortus-save-")
                .tempdir_in(
                    vault
                        .parent()
                        .ok_or_else(|| io::Error::other("note.missing_parent"))?,
                )?;
            return atomic_replace(
                path,
                bytes,
                baseline,
                replacement.path(),
                &vault,
                permissions,
            );
        }
        #[cfg(not(target_os = "android"))]
        fs::rename(staged.path(), path)?;
    } else {
        publish_new(staged.path(), path)?;
    }
    #[cfg(target_os = "macos")]
    {
        cleanup.published = true;
    }
    // 目录同步让已完成的替换尽可能经受断电；不支持目录 fsync 的平台不把成功保存降为失败。
    let _ = fs::File::open(parent).and_then(|file| file.sync_all());
    Ok(DiskVersion::new(bytes.to_vec()))
}

/// 为规范化的单文件目标暂存并原子发布。在目标卷内暂存才能保证原子替换。
pub fn atomic_replace_standalone(
    path: &Path,
    bytes: &[u8],
    baseline: Option<&DiskVersion>,
    temporary: Option<&Path>,
    permissions: Option<fs::Permissions>,
) -> Result<DiskVersion, WriteFailure> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("note.missing_parent"))?;
    if !writable_directory(parent) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "note.directory_not_writable",
        )
        .into());
    }
    let stage = |directory: &Path| {
        tempfile::Builder::new()
            .prefix(".hortus-save-")
            .tempfile_in(directory)
    };
    if let Some(staged) = temporary
        .filter(|directory| writable_directory(directory) && same_filesystem(directory, parent))
        .and_then(|directory| stage(directory).ok())
    {
        match write_standalone(&staged, path, bytes, baseline, permissions.as_ref()) {
            Err(WriteFailure::Io(error)) if error.kind() == io::ErrorKind::CrossesDevices => {}
            result => return result,
        }
    }
    let staged = stage(parent)?;
    write_standalone(&staged, path, bytes, baseline, permissions.as_ref())
}

fn same_filesystem(first: &Path, second: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        matches!((fs::metadata(first), fs::metadata(second)), (Ok(a), Ok(b)) if a.dev() == b.dev())
    }
    #[cfg(not(unix))]
    {
        // 跨卷重命名会由发布时的错误触发回退。
        let _ = (first, second);
        true
    }
}

fn write_standalone(
    staged: &tempfile::NamedTempFile,
    path: &Path,
    bytes: &[u8],
    baseline: Option<&DiskVersion>,
    permissions: Option<&fs::Permissions>,
) -> Result<DiskVersion, WriteFailure> {
    let target = match fs::symlink_metadata(path) {
        Ok(_) if baseline.is_none() => return Err(WriteFailure::Changed),
        Ok(meta) if !meta.is_file() => return Err(WriteFailure::Changed),
        Ok(meta) => Some(meta),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            if baseline.is_some() {
                return Err(WriteFailure::Missing);
            }
            None
        }
        Err(error) => return Err(error.into()),
    };
    if target.is_some() && !writable(path) {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "note.not_writable").into());
    }
    let mut file = staged.as_file();
    file.write_all(bytes)?;
    #[cfg(target_os = "macos")]
    let mut cleanup = macos::StagingCleanup::new(file);
    if let Some(meta) = target {
        #[cfg(target_os = "macos")]
        {
            let _ = meta;
            macos::copy_metadata(&fs::File::open(path)?, file)?;
        }
        #[cfg(not(target_os = "macos"))]
        file.set_permissions(meta.permissions())?;
        #[cfg(any(target_os = "linux", target_os = "android"))]
        copy_access_acl(&fs::File::open(path)?, file)?;
    } else if let Some(permissions) = permissions {
        file.set_permissions(permissions.clone())?;
    }
    file.sync_all()?;
    if let Some(baseline) = baseline {
        if fs::symlink_metadata(path).is_ok_and(|meta| !meta.is_file()) {
            return Err(WriteFailure::Changed);
        }
        let Some(found) = read_nofollow(path)? else {
            return Err(WriteFailure::Missing);
        };
        let current = found.version;
        if !baseline.matches(&current) {
            return Err(WriteFailure::Changed);
        }
        fs::rename(staged.path(), path)?;
    } else {
        publish_new(staged.path(), path)?;
    }
    #[cfg(target_os = "macos")]
    {
        cleanup.published = true;
    }
    // 与文件夹保存一致，系统不支持目录同步时保留已发布的成功结果。
    let _ = fs::File::open(path.parent().unwrap()).and_then(|file| file.sync_all());
    Ok(DiskVersion::new(bytes.to_vec()))
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn copy_access_acl(source: &fs::File, staged: &fs::File) -> io::Result<()> {
    use std::ffi::{c_char, c_int, c_void};
    use std::os::fd::AsRawFd;

    unsafe extern "C" {
        fn fgetxattr(fd: c_int, name: *const c_char, value: *mut c_void, size: usize) -> isize;
        fn fsetxattr(
            fd: c_int,
            name: *const c_char,
            value: *const c_void,
            size: usize,
            flags: c_int,
        ) -> c_int;
        fn fremovexattr(fd: c_int, name: *const c_char) -> c_int;
    }
    const ENODATA: i32 = 61;
    let name = c"system.posix_acl_access".as_ptr();
    let absent = |error: &io::Error| {
        error.raw_os_error() == Some(ENODATA) || error.kind() == io::ErrorKind::Unsupported
    };
    // Linux 的 xattr 大小上限为 64 KiB，一次读取即可取得完整 ACL。
    let mut acl = vec![0_u8; 64 * 1024];
    // 两个文件描述符和名称、缓冲区在整个同步调用期间有效。
    let size = unsafe { fgetxattr(source.as_raw_fd(), name, acl.as_mut_ptr().cast(), acl.len()) };
    if size >= 0 {
        let result = unsafe {
            fsetxattr(
                staged.as_raw_fd(),
                name,
                acl.as_ptr().cast(),
                size as usize,
                0,
            )
        };
        if result == 0 {
            return Ok(());
        }
        return Err(io::Error::last_os_error());
    }
    let error = io::Error::last_os_error();
    if !absent(&error) {
        return Err(error);
    }
    // 暂存目录可能带默认 ACL；原文件没有 ACL 时要移除继承项。
    if unsafe { fremovexattr(staged.as_raw_fd(), name) } != 0 {
        let error = io::Error::last_os_error();
        if !absent(&error) {
            return Err(error);
        }
    }
    Ok(())
}

#[cfg(target_os = "android")]
fn android_cache_to_shared_vault(temporary: &Path, vault: &Path) -> bool {
    let Some(data) = temporary.parent().and_then(Path::parent) else {
        return false;
    };
    let Some(android) = data.parent() else {
        return false;
    };
    let Some(volume) = android.parent() else {
        return false;
    };
    temporary.file_name().is_some_and(|name| name == "cache")
        && data.file_name().is_some_and(|name| name == "data")
        && android.file_name().is_some_and(|name| name == "Android")
        && volume.parent() == Some(Path::new("/storage/emulated"))
        && vault.starts_with(volume)
        && vault != volume
        && !vault.starts_with(android)
}

fn publish_new(staged: &Path, path: &Path) -> Result<(), WriteFailure> {
    match fs::hard_link(staged, path) {
        Ok(()) => Ok(()),
        Err(error) => {
            // FUSE/exFAT/FAT32/SSHFS may reject hard links; exclusive creation preserves the
            // contract of never overwriting an existing file.
            #[cfg(unix)]
            if matches!(
                error.kind(),
                io::ErrorKind::PermissionDenied
                    | io::ErrorKind::Unsupported
                    | io::ErrorKind::CrossesDevices
            ) {
                return publish_new_exclusive(staged, path);
            }
            if error.kind() == io::ErrorKind::AlreadyExists {
                Err(WriteFailure::Changed)
            } else {
                Err(error.into())
            }
        }
    }
}

/// 不带硬链接的独占发布：目标必须不存在，失败时删除刚创建的目标文件。
#[cfg(any(unix, test))]
fn publish_new_exclusive(staged: &Path, path: &Path) -> Result<(), WriteFailure> {
    let mut target = match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            return Err(WriteFailure::Changed);
        }
        Err(error) => return Err(error.into()),
    };
    let written = (|| -> io::Result<()> {
        let mut source = fs::File::open(staged)?;
        io::copy(&mut source, &mut target)?;
        if let Ok(metadata) = fs::metadata(staged) {
            target.set_permissions(metadata.permissions())?;
        }
        target.sync_all()
    })();
    if let Err(error) = written {
        drop(target);
        let _ = fs::remove_file(path);
        return Err(error.into());
    }
    Ok(())
}

pub const VOLUME_ROOT_STAGING_DIR: &str = ".hortus-tmp-save";

fn volume_root_replacement(temporary: &Path, vault: &Path) -> bool {
    #[cfg(target_os = "macos")]
    if macos::volume_root_replacement(temporary, vault) {
        return true;
    }
    #[cfg(unix)]
    {
        controlled_vault_root_staging(temporary, vault)
    }
    #[cfg(not(unix))]
    {
        let _ = (temporary, vault);
        false
    }
}

#[cfg(unix)]
fn controlled_vault_root_staging(temporary: &Path, vault: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(relative) = temporary.strip_prefix(vault) else {
        return false;
    };
    let parts: Vec<_> = relative.components().collect();
    let is_controlled = match parts.as_slice() {
        [Component::Normal(dir)] => *dir == VOLUME_ROOT_STAGING_DIR,
        [Component::Normal(dir), Component::Normal(child)] => {
            *dir == VOLUME_ROOT_STAGING_DIR
                && child.to_str().is_some_and(|name| {
                    name.starts_with("hortus-tui-stage-") || name.starts_with("hortus-tui-rb-")
                })
        }
        _ => false,
    };
    if !is_controlled {
        return false;
    }
    let staging_root = vault.join(VOLUME_ROOT_STAGING_DIR);
    // SAFETY: geteuid takes no arguments and has no preconditions.
    let uid = unsafe { libc::geteuid() };
    let private_owned_dir = |p: &Path| {
        fs::symlink_metadata(p).is_ok_and(|m| {
            !m.file_type().is_symlink() && m.is_dir() && m.uid() == uid && m.mode() & 0o077 == 0
        })
    };
    private_owned_dir(&staging_root) && private_owned_dir(temporary)
}

#[derive(Serialize, Deserialize)]
struct RecoveryData {
    vault: String,
    note: String,
    text: String,
    #[serde(default)]
    format: Format,
}

#[derive(Clone)]
pub struct Recovery {
    path: PathBuf,
    vault: String,
    note: String,
}
impl Recovery {
    pub fn standalone(cache: &Path, display_path: &Path) -> Self {
        // 链接换靶后重开同一路径时仍可恢复草稿。
        Self::new(
            &cache.join("standalone"),
            Path::new("__hortus_standalone__"),
            &display_path.to_string_lossy(),
        )
    }

    pub fn new(cache: &Path, root: &Path, note: &str) -> Self {
        let vault = root.to_string_lossy().into_owned();
        // 路径不允许 NUL，以它分隔可避免两段路径拼接产生歧义。
        let hash = fnv1a(vault.bytes().chain([0]).chain(note.bytes()));
        Self {
            path: cache.join("recovery").join(format!("{hash:016x}.json")),
            vault,
            note: note.into(),
        }
    }
    pub fn load(&self) -> io::Result<Option<String>> {
        Ok(self.load_note()?.map(|(text, _)| text))
    }
    /// 同一缓存与库下指向另一条笔记路径的恢复稿；文件内容须由调用方显式迁移。
    pub fn for_note(&self, note: &str) -> Self {
        let hash = fnv1a(self.vault.bytes().chain([0]).chain(note.bytes()));
        Self {
            path: self
                .path
                .parent()
                .unwrap_or_else(|| Path::new("/"))
                .join(format!("{hash:016x}.json")),
            vault: self.vault.clone(),
            note: note.into(),
        }
    }
    pub fn load_note(&self) -> io::Result<Option<(String, Format)>> {
        let Some(version) = read(&self.path)? else {
            return Ok(None);
        };
        let data: RecoveryData =
            serde_json::from_slice(&version.bytes).map_err(io::Error::other)?;
        if data.vault != self.vault || data.note != self.note {
            return Err(io::Error::other("note.recovery_path_mismatch"));
        }
        Ok(Some((data.text, data.format)))
    }
    pub fn write(&self, text: &str) -> io::Result<()> {
        self.write_note(text, &Format::default())
    }
    pub fn write_note(&self, text: &str, format: &Format) -> io::Result<()> {
        let parent = self.path.parent().unwrap();
        fs::create_dir_all(parent)?;
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.as_file()
                .set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        serde_json::to_writer(
            &mut file,
            &RecoveryData {
                vault: self.vault.clone(),
                note: self.note.clone(),
                text: text.into(),
                format: format.clone(),
            },
        )?;
        file.flush()?;
        file.as_file().sync_all()?;
        file.persist(&self.path).map_err(|e| e.error)?;
        Ok(())
    }
    pub fn clear(&self) -> io::Result<()> {
        match fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fnv1a_matches_fixed_vectors() {
        for (bytes, expected) in [
            (b"".as_slice(), 0xcbf29ce484222325),
            (b"a".as_slice(), 0xaf63dc4c8601ec8c),
            (b"foobar".as_slice(), 0x85944171f73967e8),
        ] {
            assert_eq!(fnv1a(bytes.iter().copied()), expected);
        }
        let cache = Path::new("/cache");
        assert_eq!(
            Recovery::new(cache, Path::new("/one"), "a.md").path,
            cache.join("recovery/c2874b21d0791fa4.json")
        );
        assert_ne!(
            Recovery::new(cache, Path::new("/ab"), "c.md").path,
            Recovery::new(cache, Path::new("/a"), "bc.md").path
        );
    }

    #[test]
    fn new_note_cannot_clobber_a_file_created_after_the_final_check() {
        let base = tempfile::tempdir().unwrap();
        let path = base.path().join("note.md");
        let staged = base.path().join("staged");
        fs::write(&staged, "mine").unwrap();
        assert!(read(&path).unwrap().is_none());
        // 模拟另一个进程在最终核对和发布之间创建同名文件。
        fs::write(&path, "theirs").unwrap();
        assert!(matches!(
            publish_new(&staged, &path),
            Err(WriteFailure::Changed)
        ));
        assert_eq!(fs::read_to_string(&path).unwrap(), "theirs");
    }

    #[test]
    fn exclusive_publish_writes_the_staged_bytes() {
        let base = tempfile::tempdir().unwrap();
        let path = base.path().join("note.md");
        let staged = base.path().join("staged");
        fs::write(&staged, b"# new\n\xe4\xb8\xad\xe6\x96\x87\n").unwrap();
        publish_new_exclusive(&staged, &path).unwrap();
        assert_eq!(
            fs::read(&path).unwrap(),
            b"# new\n\xe4\xb8\xad\xe6\x96\x87\n"
        );
    }

    #[test]
    fn exclusive_publish_keeps_an_existing_target() {
        let base = tempfile::tempdir().unwrap();
        let path = base.path().join("note.md");
        let staged = base.path().join("staged");
        fs::write(&staged, "mine").unwrap();
        fs::write(&path, "theirs").unwrap();
        assert!(matches!(
            publish_new_exclusive(&staged, &path),
            Err(WriteFailure::Changed)
        ));
        assert_eq!(fs::read_to_string(&path).unwrap(), "theirs");
    }
}
