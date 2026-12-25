//! Open each vault component relative to its parent with symlink following disabled.
//! Keep the parent descriptor through publication so replacing its path with a
//! symlink cannot redirect an operation.

use super::{check_size, failure};
use hortus_vault::{file_kind, note::DiskVersion};
#[cfg(any(target_os = "macos", not(unix)))]
use std::fs;
use std::{
    fs::File,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

#[cfg(unix)]
use rustix::fs::{self as fd, AtFlags, Mode, OFlags};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

pub(super) const MAX_DIR_DEPTH: usize = 64;

#[cfg(test)]
thread_local! {
    static FORCE_XDEV: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
fn xdev_injected() -> bool {
    FORCE_XDEV.with(|flag| flag.get())
}

#[cfg(test)]
pub(in crate::api) struct XdevFaultGuard;

#[cfg(test)]
impl XdevFaultGuard {
    pub(in crate::api) fn enable() -> Self {
        FORCE_XDEV.with(|flag| flag.set(true));
        Self
    }
}

#[cfg(test)]
impl Drop for XdevFaultGuard {
    fn drop(&mut self) {
        FORCE_XDEV.with(|flag| flag.set(false));
    }
}

pub(super) struct Paths {
    root: PathBuf,
    #[cfg(unix)]
    directory: File,
}

impl Paths {
    pub(super) fn new(root: PathBuf) -> io::Result<Self> {
        let root = root.canonicalize()?;
        if !root.is_dir() {
            return Err(failure("vault.select_folder"));
        }
        #[cfg(unix)]
        let directory = open_dir(&root)?;
        Ok(Self {
            root,
            #[cfg(unix)]
            directory,
        })
    }

    pub(super) fn root(&self) -> &Path {
        &self.root
    }

    #[cfg(unix)]
    pub(super) fn dir(&self, relative: &Path) -> io::Result<File> {
        let mut dir = self.directory.try_clone()?;
        for part in relative.components() {
            let std::path::Component::Normal(name) = part else {
                return Err(failure("tool.invalid_path"));
            };
            dir = File::from(fd::openat(&dir, name, dir_flags(), Mode::empty())?);
        }
        Ok(dir)
    }

    pub(super) fn note(&self, relative: &str) -> io::Result<NotePath> {
        let path = Path::new(relative);
        validate(relative)?;
        if file_kind(path).is_none() {
            return Err(failure("tool.file_type"));
        }
        let name = path
            .file_name()
            .ok_or_else(|| failure("tool.invalid_path"))?
            .to_owned();
        let parent_rel = path.parent().ok_or_else(|| failure("tool.invalid_path"))?;
        let protected = is_protected_root_note(parent_rel, &name);
        #[cfg(unix)]
        {
            let parent = self.dir(parent_rel)?;
            Ok(NotePath {
                name,
                protected,
                parent,
            })
        }
        #[cfg(not(unix))]
        {
            let target = hortus_vault::note::note_path(&self.root, relative)?;
            if target.parent().is_none_or(|parent| {
                parent.canonicalize().is_err() || !parent.starts_with(&self.root)
            }) {
                return Err(failure("tool.invalid_path"));
            }
            Ok(NotePath {
                name,
                protected,
                target,
            })
        }
    }

    pub(super) fn directory_entries(
        &self,
        relative: &Path,
        cancel: &super::ApiCancellation,
    ) -> io::Result<Vec<(String, bool)>> {
        #[cfg(unix)]
        {
            let dir = self.dir(relative)?;
            let mut entries = Vec::new();
            for entry in fd::Dir::read_from(&dir)? {
                super::check_cancel(cancel)?;
                let entry = entry?;
                let Ok(name) = entry.file_name().to_str() else {
                    continue;
                };
                if !allowed_component(name) {
                    continue;
                }
                let stat = match fd::statat(&dir, entry.file_name(), AtFlags::SYMLINK_NOFOLLOW) {
                    Ok(stat) => stat,
                    Err(rustix::io::Errno::NOENT) => continue,
                    Err(error) => return Err(error.into()),
                };
                let kind = fd::FileType::from_raw_mode(stat.st_mode);
                if kind == fd::FileType::Directory {
                    entries.push((name.to_owned(), true));
                } else if kind == fd::FileType::RegularFile
                    && file_kind(name).is_some()
                    && check_size(Path::new(name), stat.st_size as u64).is_ok()
                {
                    entries.push((name.to_owned(), false));
                }
            }
            Ok(entries)
        }
        #[cfg(not(unix))]
        {
            let base = if relative.as_os_str().is_empty() {
                self.root.clone()
            } else {
                hortus_vault::note::note_path(
                    &self.root,
                    relative
                        .to_str()
                        .ok_or_else(|| failure("tool.invalid_path"))?,
                )?
            };
            let mut entries = Vec::new();
            for entry in fs::read_dir(base)? {
                super::check_cancel(cancel)?;
                let entry = entry?;
                let Ok(name) = entry.file_name().into_string() else {
                    continue;
                };
                if !allowed_component(&name) {
                    continue;
                }
                let kind = entry.file_type()?;
                if kind.is_dir() {
                    entries.push((name, true));
                } else if kind.is_file()
                    && file_kind(&name).is_some()
                    && check_size(Path::new(&name), entry.metadata()?.len()).is_ok()
                {
                    entries.push((name, false));
                }
            }
            Ok(entries)
        }
    }
}

pub(super) fn is_protected_root_note(parent: &Path, name: &std::ffi::OsStr) -> bool {
    parent.as_os_str().is_empty()
        && name
            .to_str()
            .is_some_and(|name| name.eq_ignore_ascii_case("AGENTS.md"))
}

pub(super) fn validate(path: &str) -> io::Result<()> {
    if path.contains('\\') || !path.split('/').all(allowed_component) {
        return Err(failure("tool.invalid_path"));
    }
    Ok(())
}

fn allowed_component(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && name != "node_modules"
        && !name.contains('\\')
        && (!cfg!(windows) || !name.contains(':'))
        && !name.chars().any(char::is_control)
}

pub(super) struct NotePath {
    name: std::ffi::OsString,
    protected: bool,
    #[cfg(unix)]
    parent: File,
    #[cfg(not(unix))]
    target: PathBuf,
}

#[cfg(unix)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct FileStamp {
    dev: u64,
    ino: u64,
    len: u64,
    mtime_sec: i64,
    mtime_nsec: i64,
}

#[cfg(not(unix))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct FileStamp {
    len: u64,
    mtime: Option<std::time::SystemTime>,
}

impl NotePath {
    pub(super) fn ensure_writable_path(&self) -> io::Result<()> {
        if self.protected {
            Err(failure("tool.protected_path"))
        } else {
            Ok(())
        }
    }

    pub(super) fn stamp(&self) -> io::Result<FileStamp> {
        #[cfg(unix)]
        {
            let stat = fd::statat(&self.parent, &self.name, AtFlags::SYMLINK_NOFOLLOW)?;
            if fd::FileType::from_raw_mode(stat.st_mode) != fd::FileType::RegularFile {
                return Err(failure("tool.not_file"));
            }
            Ok(FileStamp {
                #[allow(clippy::unnecessary_cast)]
                dev: stat.st_dev as u64,
                ino: stat.st_ino,
                len: stat.st_size as u64,
                mtime_sec: stat.st_mtime as i64,
                mtime_nsec: stat.st_mtime_nsec as i64,
            })
        }
        #[cfg(not(unix))]
        {
            let meta = fs::symlink_metadata(&self.target)?;
            if !meta.is_file() {
                return Err(failure("tool.not_file"));
            }
            Ok(FileStamp {
                len: meta.len(),
                mtime: meta.modified().ok(),
            })
        }
    }

    fn open(&self) -> io::Result<File> {
        #[cfg(unix)]
        let file = File::from(fd::openat(
            &self.parent,
            &self.name,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )?);
        #[cfg(not(unix))]
        let file = super::super::guide::open_regular(&self.target)?;
        if !file.metadata()?.is_file() {
            return Err(failure("tool.not_file"));
        }
        Ok(file)
    }

    pub(super) fn check(&self, allow_missing: bool) -> io::Result<()> {
        #[cfg(unix)]
        let size = fd::statat(&self.parent, &self.name, AtFlags::SYMLINK_NOFOLLOW)
            .map_err(io::Error::from)
            .and_then(|stat| {
                if fd::FileType::from_raw_mode(stat.st_mode) != fd::FileType::RegularFile {
                    return Err(failure("tool.not_file"));
                }
                Ok(stat.st_size as u64)
            });
        #[cfg(not(unix))]
        let size = fs::symlink_metadata(&self.target).and_then(|meta| {
            if !meta.is_file() {
                return Err(failure("tool.not_file"));
            }
            Ok(meta.len())
        });
        match size {
            Ok(size) => check_size(Path::new(&self.name), size),
            Err(error) if allow_missing && error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }

    pub(super) fn read(&self) -> io::Result<DiskVersion> {
        let file = self.open()?;
        let name = Path::new(&self.name);
        check_size(name, file.metadata()?.len())?;
        let mut bytes = Vec::new();
        file.take(super::size_limit(name) + 1)
            .read_to_end(&mut bytes)?;
        check_size(name, bytes.len() as u64)?;
        Ok(DiskVersion::new(bytes))
    }

    pub(super) fn exists(&self) -> io::Result<bool> {
        match self.check(false) {
            Ok(()) => Ok(true),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error),
        }
    }

    pub(super) fn remove(&self) -> io::Result<()> {
        self.ensure_writable_path()?;
        self.check(false)?;
        #[cfg(unix)]
        {
            fd::unlinkat(&self.parent, &self.name, AtFlags::empty())?;
            let _ = self.parent.sync_all();
        }
        #[cfg(not(unix))]
        fs::remove_file(&self.target)?;
        Ok(())
    }

    pub(super) fn save(
        &self,
        bytes: &[u8],
        baseline: Option<&DiskVersion>,
        staging: &Staging,
    ) -> io::Result<DiskVersion> {
        self.ensure_writable_path()?;
        check_size(Path::new(&self.name), bytes.len() as u64)?;
        self.check(baseline.is_none())?;
        #[cfg(unix)]
        {
            let mut staged = tempfile::NamedTempFile::new_in(staging.temporary.path())?;
            let name = staged
                .path()
                .file_name()
                .ok_or_else(|| failure("tool.invalid_path"))?;
            let name = name.to_owned();
            staged.write_all(bytes)?;
            if baseline.is_some() {
                let source = self.open()?;
                preserve_permissions(&source, staged.as_file())?;
            }
            staged.as_file().sync_all()?;
            if let Some(baseline) = baseline {
                if !baseline.matches(&self.read()?) {
                    return Err(failure("tool.changed_on_disk"));
                }
                self.replace_staged(staging, &name, baseline, staged.as_file())?;
            } else {
                publish_new(&staging.directory, &name, &self.parent, &self.name)?;
            }
            let _ = self.parent.sync_all();
        }
        #[cfg(not(unix))]
        {
            use hortus_vault::note::{WriteFailure, atomic_replace};
            return atomic_replace(
                &self.target,
                bytes,
                baseline,
                staging.temporary.path(),
                &staging.root,
                None,
            )
            .map_err(|error| match error {
                WriteFailure::Changed if baseline.is_none() => failure("tool.already_exists"),
                WriteFailure::Changed => failure("tool.changed_on_disk"),
                WriteFailure::Missing => failure("tool.not_found"),
                WriteFailure::Io(error) => error,
            });
        }
        #[cfg(unix)]
        Ok(DiskVersion::new(bytes.to_vec()))
    }

    #[cfg(unix)]
    fn replace_staged(
        &self,
        staging: &Staging,
        name: &std::ffi::OsStr,
        baseline: &DiskVersion,
        staged: &File,
    ) -> io::Result<()> {
        self.replace_with_rename(staging, baseline, staged, || {
            #[cfg(test)]
            if xdev_injected() {
                return Err(rustix::io::Errno::XDEV);
            }
            fd::renameat(&staging.directory, name, &self.parent, &self.name)
        })
    }

    #[cfg(unix)]
    fn replace_with_rename(
        &self,
        staging: &Staging,
        baseline: &DiskVersion,
        staged: &File,
        rename: impl FnOnce() -> rustix::io::Result<()>,
    ) -> io::Result<()> {
        match rename() {
            Ok(()) => Ok(()),
            #[cfg(target_os = "android")]
            Err(error) if android_replace_needs_sibling(error, &staging.base, &staging.root) => {
                self.replace_from_sibling(&staging.root, baseline, staged)
            }
            #[cfg(not(target_os = "android"))]
            Err(rustix::io::Errno::XDEV) => {
                self.replace_from_sibling(&staging.root, baseline, staged)
            }
            Err(error) => Err(error.into()),
        }
    }

    #[cfg(unix)]
    fn replace_from_sibling(
        &self,
        root: &Path,
        baseline: &DiskVersion,
        staged: &File,
    ) -> io::Result<()> {
        use std::io::{Seek, SeekFrom};

        let attempt_sibling = (|| -> rustix::io::Result<io::Result<()>> {
            let parent = match root.parent() {
                Some(parent) if !parent.as_os_str().is_empty() => parent,
                _ => return Err(rustix::io::Errno::XDEV),
            };
            let sibling = match Staging::new(parent, root) {
                Ok(sibling) => sibling,
                Err(_) => return Err(rustix::io::Errno::XDEV),
            };
            let mut replacement = match tempfile::NamedTempFile::new_in(sibling.temporary.path()) {
                Ok(file) => file,
                Err(_) => return Err(rustix::io::Errno::XDEV),
            };
            let mut staged = staged;
            if let Err(error) = staged
                .seek(SeekFrom::Start(0))
                .and_then(|_| io::copy(&mut staged, replacement.as_file_mut()))
                .and_then(|_| preserve_permissions(staged, replacement.as_file()))
                .and_then(|_| replacement.as_file().sync_all())
            {
                return Ok(Err(error));
            }
            let current = match self.read() {
                Ok(current) => current,
                Err(error) => return Ok(Err(error)),
            };
            if !baseline.matches(&current) {
                return Ok(Err(failure("tool.changed_on_disk")));
            }
            let name = match replacement.path().file_name() {
                Some(name) => name,
                None => return Ok(Err(failure("tool.invalid_path"))),
            };
            #[cfg(test)]
            if xdev_injected() {
                return Err(rustix::io::Errno::XDEV);
            }
            fd::renameat(&sibling.directory, name, &self.parent, &self.name)?;
            Ok(Ok(()))
        })();

        match attempt_sibling {
            Ok(result) => result,
            Err(rustix::io::Errno::XDEV) => self.replace_in_place(baseline, staged),
            Err(error) => Err(error.into()),
        }
    }

    #[cfg(unix)]
    fn replace_in_place(&self, baseline: &DiskVersion, staged: &File) -> io::Result<()> {
        use std::io::{Seek, SeekFrom};

        let mut target = File::from(fd::openat(
            &self.parent,
            &self.name,
            OFlags::RDWR | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )?);
        let expected = fd::fstat(&target)?;
        if fd::FileType::from_raw_mode(expected.st_mode) != fd::FileType::RegularFile {
            return Err(failure("tool.not_file"));
        }
        if target.metadata()?.permissions().mode() & 0o222 == 0 {
            return Err(io::Error::from(io::ErrorKind::PermissionDenied));
        }
        let matches_target = || {
            fd::statat(&self.parent, &self.name, AtFlags::SYMLINK_NOFOLLOW).is_ok_and(|current| {
                current.st_dev == expected.st_dev && current.st_ino == expected.st_ino
            })
        };
        if !matches_target() {
            return Err(failure("tool.changed_on_disk"));
        }
        let name = Path::new(&self.name);
        check_size(name, expected.st_size as u64)?;
        let mut current = Vec::new();
        target
            .try_clone()?
            .take(super::size_limit(name) + 1)
            .read_to_end(&mut current)?;
        if !baseline.matches(&DiskVersion::new(current)) || !matches_target() {
            return Err(failure("tool.changed_on_disk"));
        }
        let mut staged = staged;
        staged.seek(SeekFrom::Start(0))?;
        target.seek(SeekFrom::Start(0))?;
        target.set_len(0)?;
        let copy = io::copy(&mut staged, &mut target).and_then(|_| target.sync_all());
        if let Err(error) = copy {
            // Best-effort restore on the exact same open descriptor.
            let _ = target.seek(SeekFrom::Start(0));
            let _ = target.set_len(0);
            let _ = target.write_all(&baseline.bytes);
            let _ = target.sync_all();
            return Err(error);
        }
        Ok(())
    }

    pub(super) fn move_to(&self, target: &NotePath) -> io::Result<()> {
        self.ensure_writable_path()?;
        target.ensure_writable_path()?;
        self.check(false)?;
        if target.exists()? {
            return Err(failure("tool.already_exists"));
        }
        #[cfg(unix)]
        {
            publish_new(&self.parent, &self.name, &target.parent, &target.name)?;
            let _ = self.parent.sync_all();
            let _ = target.parent.sync_all();
        }
        #[cfg(not(unix))]
        {
            fs::hard_link(&self.target, &target.target)?;
            if let Err(error) = fs::remove_file(&self.target) {
                fs::remove_file(&target.target)?;
                return Err(error);
            }
        }
        Ok(())
    }
}

pub(super) struct Staging {
    temporary: tempfile::TempDir,
    #[cfg(unix)]
    directory: File,
    #[cfg(target_os = "android")]
    base: PathBuf,
    root: PathBuf,
}

impl Staging {
    pub(super) fn new(base: &Path, root: &Path) -> io::Result<Self> {
        let base = base.canonicalize()?;
        if base.starts_with(root) && !is_mac_volume_replacement(&base, root) {
            return Err(failure("tool.temporary_inside_vault"));
        }
        let temporary = tempfile::Builder::new()
            .prefix("hortus-api-save-")
            .tempdir_in(&base)?;
        #[cfg(unix)]
        let directory = open_dir(temporary.path())?;
        Ok(Self {
            temporary,
            #[cfg(unix)]
            directory,
            #[cfg(target_os = "android")]
            base,
            root: root.to_owned(),
        })
    }
}

#[cfg(unix)]
fn publish_new(
    from: &File,
    source: &std::ffi::OsStr,
    to: &File,
    target: &std::ffi::OsStr,
) -> io::Result<()> {
    #[cfg(any(target_os = "macos", target_os = "linux", target_os = "android"))]
    {
        #[cfg(test)]
        let renamed = if xdev_injected() {
            Err(rustix::io::Errno::XDEV)
        } else {
            fd::renameat_with(from, source, to, target, fd::RenameFlags::NOREPLACE)
        };
        #[cfg(not(test))]
        let renamed = fd::renameat_with(from, source, to, target, fd::RenameFlags::NOREPLACE);
        match renamed {
            Ok(()) => return Ok(()),
            Err(
                rustix::io::Errno::NOSYS | rustix::io::Errno::NOTSUP | rustix::io::Errno::INVAL,
            ) => {}
            Err(rustix::io::Errno::XDEV) => {
                return publish_new_exclusive(from, source, to, target);
            }
            Err(error) => return Err(error.into()),
        }
    }
    // Older filesystems can still publish exclusively by linking.
    match fd::linkat(from, source, to, target, AtFlags::empty()) {
        Ok(()) => {}
        #[cfg(target_os = "android")]
        Err(
            rustix::io::Errno::ACCESS
            | rustix::io::Errno::PERM
            | rustix::io::Errno::XDEV
            | rustix::io::Errno::NOTSUP,
        ) => {
            return publish_new_exclusive(from, source, to, target);
        }
        #[cfg(not(target_os = "android"))]
        Err(rustix::io::Errno::XDEV) => {
            return publish_new_exclusive(from, source, to, target);
        }
        Err(error) => return Err(error.into()),
    }
    if let Err(error) = fd::unlinkat(from, source, AtFlags::empty()) {
        fd::unlinkat(to, target, AtFlags::empty())?;
        return Err(error.into());
    }
    Ok(())
}

#[cfg(all(unix, any(target_os = "android", test)))]
fn android_replace_needs_sibling(error: rustix::io::Errno, base: &Path, root: &Path) -> bool {
    let Some(package_root) = base.parent() else {
        return false;
    };
    let Some(data) = package_root.parent() else {
        return false;
    };
    let Some(android) = data.parent() else {
        return false;
    };
    let Some(volume) = android.parent() else {
        return false;
    };
    error == rustix::io::Errno::XDEV
        && base.ends_with("cache")
        && data.ends_with("data")
        && android.ends_with("Android")
        && volume.parent() == Some(Path::new("/storage/emulated"))
        && root.starts_with(volume)
        && root != volume
        && !root.starts_with(android)
}

#[cfg(unix)]
fn publish_new_exclusive(
    from: &File,
    source_name: &std::ffi::OsStr,
    to: &File,
    target_name: &std::ffi::OsStr,
) -> io::Result<()> {
    let mut source = File::from(fd::openat(
        from,
        source_name,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )?);
    let metadata = fd::fstat(&source)?;
    if fd::FileType::from_raw_mode(metadata.st_mode) != fd::FileType::RegularFile {
        return Err(failure("tool.not_file"));
    }
    let mut target = File::from(fd::openat(
        to,
        target_name,
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::RUSR | Mode::WUSR,
    )?);
    let written = fd::fstat(&target)?;
    let matches_file = |dir: &File, name: &std::ffi::OsStr, expected: fd::Stat| {
        fd::statat(dir, name, AtFlags::SYMLINK_NOFOLLOW).is_ok_and(|current| {
            current.st_dev == expected.st_dev && current.st_ino == expected.st_ino
        })
    };
    let result = (|| {
        io::copy(&mut source, &mut target)?;
        target.set_permissions(source.metadata()?.permissions())?;
        target.sync_all()?;
        if !matches_file(from, source_name, metadata) || !matches_file(to, target_name, written) {
            return Err(failure("tool.changed_on_disk"));
        }
        fd::unlinkat(from, source_name, AtFlags::empty())?;
        Ok(())
    })();
    if result.is_err() && matches_file(to, target_name, written) {
        let _ = fd::unlinkat(to, target_name, AtFlags::empty());
    }
    result
}

#[cfg(unix)]
fn dir_flags() -> OFlags {
    OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC
}

#[cfg(unix)]
fn open_dir(path: &Path) -> io::Result<File> {
    Ok(File::from(fd::open(path, dir_flags(), Mode::empty())?))
}

#[cfg(unix)]
fn preserve_permissions(source: &File, staged: &File) -> io::Result<()> {
    let permissions = source.metadata()?.permissions();
    if permissions.mode() & 0o222 == 0 {
        return Err(io::Error::from(io::ErrorKind::PermissionDenied));
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::fd::AsRawFd;
        // The descriptors stay open for this call. A null state uses the system defaults.
        let status = unsafe {
            libc::fcopyfile(
                source.as_raw_fd(),
                staged.as_raw_fd(),
                std::ptr::null_mut(),
                libc::COPYFILE_METADATA,
            )
        };
        if status != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    staged.set_permissions(permissions)
}

fn is_mac_volume_replacement(base: &Path, root: &Path) -> bool {
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::MetadataExt;
        // geteuid takes no pointers and owns no resources.
        let uid = unsafe { libc::geteuid() };
        let volume_root = root == Path::new("/")
            || root.parent().is_some_and(|parent| {
                fs::metadata(root).is_ok_and(|root| {
                    fs::metadata(parent).is_ok_and(|parent| root.dev() != parent.dev())
                })
            });
        let components: Vec<_> = base
            .strip_prefix(root)
            .into_iter()
            .flat_map(Path::iter)
            .collect();
        volume_root
            && matches!(&components[..], [top, owner, nested, directory]
            if *top == ".TemporaryItems" && *owner == format!("folders.{uid}").as_str()
            && *nested == "TemporaryItems"
            && directory.to_str().is_some_and(|name| name.starts_with("NSIRD_")))
            && fs::metadata(base)
                .is_ok_and(|meta| meta.is_dir() && meta.uid() == uid && meta.mode() & 0o077 == 0)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (base, root);
        false
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn exclusive_publication_keeps_existing_files_and_cleans_source_on_success() {
        let temp = tempfile::tempdir().unwrap();
        let dir = open_dir(temp.path()).unwrap();
        let source = std::ffi::OsStr::new("source.md");
        let target = std::ffi::OsStr::new("target.md");
        let source_path = temp.path().join(source);
        let target_path = temp.path().join(target);
        std::fs::write(&source_path, b"new").unwrap();
        std::fs::write(&target_path, b"existing").unwrap();
        assert_eq!(
            publish_new_exclusive(&dir, source, &dir, target)
                .unwrap_err()
                .kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(std::fs::read(&source_path).unwrap(), b"new");
        assert_eq!(std::fs::read(&target_path).unwrap(), b"existing");
        std::fs::remove_file(&target_path).unwrap();
        std::os::unix::fs::symlink(&source_path, &target_path).unwrap();
        assert!(publish_new_exclusive(&dir, source, &dir, target).is_err());
        assert_eq!(std::fs::read(&source_path).unwrap(), b"new");
        std::fs::remove_file(&target_path).unwrap();
        publish_new_exclusive(&dir, source, &dir, target).unwrap();
        assert!(!source_path.exists());
        assert_eq!(std::fs::read(&target_path).unwrap(), b"new");
    }

    #[test]
    fn android_cross_device_replace_is_scoped_to_shared_vault_below_volume_root() {
        use rustix::io::Errno;
        let cache = Path::new("/storage/emulated/0/Android/data/app/cache");
        let vault = Path::new("/storage/emulated/0/Notes");
        assert!(android_replace_needs_sibling(Errno::XDEV, cache, vault));
        assert!(!android_replace_needs_sibling(Errno::ACCESS, cache, vault));
        assert!(!android_replace_needs_sibling(
            Errno::XDEV,
            cache,
            Path::new("/storage/emulated/0"),
        ));
        assert!(!android_replace_needs_sibling(
            Errno::XDEV,
            cache,
            Path::new("/storage/emulated/0/Android/data/app/files/Notes"),
        ));
    }

    #[test]
    fn sibling_replacement_rechecks_baseline_and_removes_staging() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("vault");
        std::fs::create_dir(&root).unwrap();
        let path = root.join("note.md");
        std::fs::write(&path, b"old").unwrap();
        let paths = Paths::new(root.canonicalize().unwrap()).unwrap();
        let note = paths.note("note.md").unwrap();
        let mut staged = tempfile::tempfile().unwrap();
        staged.write_all(b"new").unwrap();
        assert!(
            note.replace_from_sibling(paths.root(), &DiskVersion::new(b"stale".to_vec()), &staged)
                .is_err()
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"old");
        note.replace_from_sibling(paths.root(), &DiskVersion::new(b"old".to_vec()), &staged)
            .unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        assert_eq!(temp.path().read_dir().unwrap().count(), 1);
    }

    #[test]
    fn xdev_replace_falls_back_to_sibling_and_in_place_without_losing_baseline() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("vault");
        let staging_dir = temp.path().join("staging");
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir(&staging_dir).unwrap();
        let path = root.join("note.md");
        std::fs::write(&path, b"old-content").unwrap();
        let paths = Paths::new(root.canonicalize().unwrap()).unwrap();
        let note = paths.note("note.md").unwrap();
        let staging = Staging::new(&staging_dir, paths.root()).unwrap();
        let mut staged = tempfile::tempfile().unwrap();
        staged.write_all(b"updated-content").unwrap();
        note.replace_with_rename(
            &staging,
            &DiskVersion::new(b"old-content".to_vec()),
            &staged,
            || Err(rustix::io::Errno::XDEV),
        )
        .unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"updated-content");
        // Verify in-place fallback directly (e.g., when vault parent is also cross-device or unwritable).
        note.replace_in_place(&DiskVersion::new(b"stale".to_vec()), &staged)
            .unwrap_err();
        assert_eq!(std::fs::read(&path).unwrap(), b"updated-content");
        staged.set_len(0).unwrap();
        use std::io::{Seek, SeekFrom};
        staged.seek(SeekFrom::Start(0)).unwrap();
        staged.write_all(b"in-place-ok").unwrap();
        note.replace_in_place(&DiskVersion::new(b"updated-content".to_vec()), &staged)
            .unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"in-place-ok");
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1);
    }
}
