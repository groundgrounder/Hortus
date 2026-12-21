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
        #[cfg(unix)]
        {
            let parent = self.dir(path.parent().ok_or_else(|| failure("tool.invalid_path"))?)?;
            Ok(NotePath { name, parent })
        }
        #[cfg(not(unix))]
        {
            let target = hortus_vault::note::note_path(&self.root, relative)?;
            if target.parent().is_none_or(|parent| {
                parent.canonicalize().is_err() || !parent.starts_with(&self.root)
            }) {
                return Err(failure("tool.invalid_path"));
            }
            Ok(NotePath { name, target })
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
    #[cfg(unix)]
    parent: File,
    #[cfg(not(unix))]
    target: PathBuf,
}

impl NotePath {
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
                fd::renameat(&staging.directory, &name, &self.parent, &self.name)?;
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

    pub(super) fn move_to(&self, target: &NotePath) -> io::Result<()> {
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
    #[cfg(not(unix))]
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
            .tempdir_in(base)?;
        #[cfg(unix)]
        let directory = open_dir(temporary.path())?;
        Ok(Self {
            temporary,
            #[cfg(unix)]
            directory,
            #[cfg(not(unix))]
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
    match fd::renameat_with(from, source, to, target, fd::RenameFlags::NOREPLACE) {
        Ok(()) => return Ok(()),
        Err(rustix::io::Errno::NOSYS | rustix::io::Errno::NOTSUP | rustix::io::Errno::INVAL) => {}
        Err(error) => return Err(error.into()),
    }
    // Older filesystems can still publish exclusively by linking.
    fd::linkat(from, source, to, target, AtFlags::empty())?;
    if let Err(error) = fd::unlinkat(from, source, AtFlags::empty()) {
        fd::unlinkat(to, target, AtFlags::empty())?;
        return Err(error.into());
    }
    Ok(())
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
    use std::os::unix::fs::PermissionsExt;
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
