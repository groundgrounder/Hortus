use hortus_ffi::{
    DocumentIssue, DocumentPersistence, DocumentSession, FileKind, SaveChoice,
    StandaloneFileWatchHandle, WorkspaceCore, resolve_vault_relative_path,
    standalone_file_kind_for_path, standalone_syntax_language_for_path,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

struct Fixture {
    directory: tempfile::TempDir,
    core: Arc<WorkspaceCore>,
}

impl Fixture {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let core = WorkspaceCore::in_directories(
            wire(&directory.path().join("config")),
            wire(&directory.path().join("cache")),
        )
        .unwrap();
        Self { directory, core }
    }

    fn write(&self, path: &str, bytes: impl AsRef<[u8]>) -> PathBuf {
        let path = self.directory.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, bytes).unwrap();
        path
    }

    fn open(&self, path: &Path) -> Arc<DocumentSession> {
        self.core.open_standalone_document(wire(path)).unwrap()
    }
}

fn wire(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[test]
fn standalone_sessions_project_supported_documents_without_folder_state() {
    let f = Fixture::new();
    let initial = f.core.session_json().unwrap();
    for (suffix, text, kind, syntax) in [
        (
            "md",
            "# Heading\n\nText with $x$.\n",
            FileKind::Markdown,
            None,
        ),
        ("mmd", "flowchart LR\nA --> B\n", FileKind::Mermaid, None),
        (
            "toml",
            "# comment\nvalue = true\n",
            FileKind::PlainText,
            Some("toml"),
        ),
        (
            "json",
            "{\"value\":42}\n",
            FileKind::PlainText,
            Some("json"),
        ),
    ] {
        for filename in [
            format!("arbitrary/file.{suffix}"),
            format!(".config/hortus/.file.{suffix}"),
        ] {
            let path = f.write(&filename, text);
            assert_eq!(standalone_file_kind_for_path(wire(&path)), Some(kind));
            assert_eq!(
                standalone_syntax_language_for_path(wire(&path)).as_deref(),
                syntax
            );
            let session = f.open(&path);
            assert!(session.is_standalone());
            assert_eq!(
                session.canonical_path(),
                wire(&path.canonicalize().unwrap())
            );
            assert_eq!(
                session.parent_dir(),
                wire(&path.parent().unwrap().canonicalize().unwrap())
            );
            assert_eq!(session.file_kind(), kind);
            let snapshot = session.snapshot().unwrap();
            assert_eq!(snapshot.text, text);
            let outline = session.outline().unwrap();
            let reading = session.reading_model().unwrap();
            let styles = session.source_styles(u64::MAX, true).unwrap();
            assert_eq!(outline.revision, snapshot.revision);
            assert_eq!(reading.revision, snapshot.revision);
            assert_eq!(styles.revision, snapshot.revision);
            assert!(reading.packed_blocks.len() > 8);
            match kind {
                FileKind::Markdown => {
                    assert_eq!(outline.headings[0].title, "Heading");
                    assert!(!styles.packed_runs.is_empty());
                    assert_eq!(session.math_blocks().unwrap().len(), 1);
                }
                FileKind::Mermaid => {
                    assert!(outline.headings.is_empty());
                    assert_eq!(snapshot.blocks.len(), 1);
                    assert_eq!(&reading.packed_blocks[40..44], &1_u32.to_le_bytes());
                }
                FileKind::PlainText => {
                    assert!(outline.headings.is_empty());
                    assert!(snapshot.blocks.is_empty());
                    assert_eq!(reading.text, text);
                }
            }
        }
    }
    assert_eq!(f.core.session_json().unwrap(), initial);
    let path = f.write("vault/nested/note.md", "note");
    let vault = path.parent().unwrap().parent().unwrap();
    assert_eq!(
        resolve_vault_relative_path(wire(vault), wire(&path)).as_deref(),
        Some("nested/note.md")
    );
    let handle = f.core.open_vault(wire(vault)).unwrap();
    f.core.save_window_session(serde_json::json!({
            "windows": [{"id": "one", "path": wire(vault), "tabs": ["nested/note.md"], "selected": "nested/note.md"}],
            "recent": [{"path": wire(vault), "tabs": ["nested/note.md"], "selected": "nested/note.md"}]
    }).to_string()).unwrap();
    let populated = f.core.session_json().unwrap();
    assert_ne!(populated, initial);
    f.open(&path).replace(0, 0, "edit ".into()).unwrap();
    assert_eq!(f.core.session_json().unwrap(), populated);
    handle.close();
}

#[test]
fn standalone_saves_with_each_staging_choice_and_preserves_bom_and_crlf() {
    let f = Fixture::new();
    let path = f.write(".config/.note.md", b"\xef\xbb\xbf# Note\r\n\r\nBody\r\n");
    let staging = f.directory.path().join("staging");
    fs::create_dir(&staging).unwrap();
    let session = f.open(&path);
    assert_eq!(session.snapshot().unwrap().text, "# Note\n\nBody\n");
    for temporary in [wire(&staging), String::new(), wire(&staging.join("absent"))] {
        session.replace(0, 0, "line\n".into()).unwrap();
        let saved = session.save(temporary, SaveChoice::Normal).unwrap();
        assert_eq!(saved.issue, DocumentIssue::None);
        assert_eq!(saved.persistence, DocumentPersistence::Persisted);
        assert!(!saved.dirty);
    }
    session.replace(0, 0, "close\n".into()).unwrap();
    assert_eq!(
        session.prepare_close(String::new(), true).persistence,
        DocumentPersistence::Persisted
    );
    assert_eq!(
        fs::read(&path).unwrap(),
        b"\xef\xbb\xbfclose\r\nline\r\nline\r\nline\r\n# Note\r\n\r\nBody\r\n"
    );
    assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
    assert_eq!(fs::read_dir(staging).unwrap().count(), 0);
    assert_eq!(
        session
            .relocate("elsewhere.md".into())
            .err()
            .unwrap()
            .to_string(),
        "document.standalone_unsupported"
    );
}

#[test]
fn standalone_handles_external_changes_conflict_copy_and_recreation() {
    let f = Fixture::new();
    let path = f.write("note.md", "original");
    let session = f.open(&path);
    fs::write(&path, "external").unwrap();
    let proposal = session.refresh().unwrap();
    assert_eq!(proposal.text.as_deref(), Some("external"));
    assert_eq!(session.snapshot().unwrap().text, "original");
    session.accept_external(proposal.revision).unwrap();
    assert_eq!(session.snapshot().unwrap().text, "external");

    session.replace(0, 0, "mine ".into()).unwrap();
    fs::write(&path, "other").unwrap();
    assert_eq!(session.refresh().unwrap().issue, DocumentIssue::Conflict);
    assert_eq!(
        session
            .save(String::new(), SaveChoice::Normal)
            .unwrap()
            .issue,
        DocumentIssue::Conflict
    );
    let saved = session.save(String::new(), SaveChoice::KeepMine).unwrap();
    assert_eq!(saved.issue, DocumentIssue::None);
    assert_eq!(fs::read_to_string(&path).unwrap(), "mine external");

    session.replace(0, 0, "draft ".into()).unwrap();
    fs::write(&path, "theirs").unwrap();
    assert_eq!(session.refresh().unwrap().issue, DocumentIssue::Conflict);
    let existing_copy = f.write("note (conflict copy).md", "existing");
    let copied = session
        .save(String::new(), SaveChoice::ConflictCopy)
        .unwrap();
    let copy = PathBuf::from(copied.copy_path.unwrap());
    assert!(copy.is_absolute());
    assert_eq!(copy.file_name().unwrap(), "note (conflict copy) 2.md");
    assert_eq!(fs::read_to_string(copy).unwrap(), "draft mine external");
    assert_eq!(fs::read_to_string(existing_copy).unwrap(), "existing");
    assert_eq!(fs::read_to_string(&path).unwrap(), "theirs");
    session.accept_external(copied.revision).unwrap();

    fs::remove_file(&path).unwrap();
    assert_eq!(session.refresh().unwrap().issue, DocumentIssue::Missing);
    let recreated = session.save(String::new(), SaveChoice::Recreate).unwrap();
    assert_eq!(recreated.issue, DocumentIssue::None);
    assert_eq!(fs::read_to_string(&path).unwrap(), "theirs");
}

#[test]
fn standalone_recovery_is_independent_of_folder_recovery() {
    let f = Fixture::new();
    let path = f.write("vault/note.md", "disk");
    let open_folder = || {
        f.core
            .open_document(wire(path.parent().unwrap()), "note.md".into())
            .unwrap()
    };
    let folder = open_folder();
    folder.replace(0, 0, "folder ".into()).unwrap();
    folder.checkpoint().unwrap();
    drop(folder);
    let standalone = f.open(&path);
    assert_eq!(standalone.initial().unwrap().issue, DocumentIssue::None);
    standalone.replace(0, 0, "standalone ".into()).unwrap();
    assert_eq!(
        standalone.prepare_close(String::new(), false).persistence,
        DocumentPersistence::RecoveryDraft
    );
    drop(standalone);

    let standalone = f.open(&path);
    assert_eq!(standalone.initial().unwrap().issue, DocumentIssue::Recovery);
    assert_eq!(
        standalone.recover(true).unwrap().text.as_deref(),
        Some("standalone disk")
    );
    assert_eq!(
        standalone
            .save(String::new(), SaveChoice::Normal)
            .unwrap()
            .persistence,
        DocumentPersistence::Persisted
    );
    assert_eq!(f.open(&path).initial().unwrap().issue, DocumentIssue::None);
    let folder = open_folder();
    assert_eq!(folder.initial().unwrap().issue, DocumentIssue::Recovery);
    assert_eq!(
        folder.recover(true).unwrap().text.as_deref(),
        Some("folder disk")
    );
}

#[cfg(unix)]
#[test]
fn standalone_link_saves_target_and_revalidates_atomic_retargeting() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let f = Fixture::new();
    let first = f.write("first/document", "# First");
    let second = f.write("second/document", "# Second");
    let alias = f.directory.path().join("alias.md");
    symlink(&first, &alias).unwrap();
    let session = f.open(&alias);
    assert_eq!(session.file_kind(), FileKind::Markdown);
    session.replace(0, 0, "edit ".into()).unwrap();
    f.write("first/theirs", "external");
    fs::rename(first.with_file_name("theirs"), &first).unwrap();
    assert_eq!(session.refresh().unwrap().issue, DocumentIssue::Conflict);
    let copy = session
        .save(String::new(), SaveChoice::ConflictCopy)
        .unwrap();
    assert_eq!(
        copy.copy_path.as_deref(),
        Some(
            wire(
                &first
                    .canonicalize()
                    .unwrap()
                    .with_file_name("document (conflict copy).md")
            )
            .as_str()
        )
    );
    assert_eq!(fs::read_to_string(&first).unwrap(), "external");
    session.save(String::new(), SaveChoice::KeepMine).unwrap();
    assert!(fs::symlink_metadata(&alias).unwrap().is_symlink());
    assert_eq!(fs::read_to_string(&first).unwrap(), "edit # First");

    let replacement = f.directory.path().join("incoming");
    symlink(&second, &replacement).unwrap();
    fs::rename(&replacement, &alias).unwrap();
    let changed = session.refresh().unwrap();
    assert_eq!(changed.text.as_deref(), Some("# Second"));
    assert_eq!(
        session.canonical_path(),
        wire(&second.canonicalize().unwrap())
    );
    assert_eq!(
        session.parent_dir(),
        wire(&second.parent().unwrap().canonicalize().unwrap())
    );
    session.accept_external(changed.revision).unwrap();

    let readonly = f.write("readonly/config", "fixed");
    fs::set_permissions(&readonly, fs::Permissions::from_mode(0o444)).unwrap();
    symlink(&readonly, &replacement).unwrap();
    fs::rename(&replacement, &alias).unwrap();
    let external = session.use_disk().unwrap();
    assert_eq!(
        external.read_only_reason.as_deref(),
        Some("readonly.no_write_permission")
    );
    assert_eq!(
        f.open(&alias)
            .initial()
            .unwrap()
            .read_only_reason
            .as_deref(),
        Some("readonly.no_write_permission")
    );
    assert_eq!(
        session
            .replace(0, 0, "blocked".into())
            .unwrap_err()
            .to_string(),
        "document.read_only"
    );
    fs::remove_file(&readonly).unwrap();
    assert_eq!(session.refresh().unwrap().issue, DocumentIssue::Missing);
    assert_eq!(session.use_disk().unwrap().issue, DocumentIssue::Missing);
}

#[cfg(unix)]
#[test]
fn standalone_checks_retargeted_plain_text_size_and_read_only_parent() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let f = Fixture::new();
    let small = f.write("small/config", "{}");
    let large = f.write("large/config", "");
    let alias = f.directory.path().join(".config.json");
    symlink(&small, &alias).unwrap();
    let session = f.open(&alias);
    fs::OpenOptions::new()
        .write(true)
        .open(&large)
        .unwrap()
        .set_len(hortus_vault::PLAIN_TEXT_MAX_BYTES + 1)
        .unwrap();
    let replacement = f.directory.path().join("incoming");
    symlink(&large, &replacement).unwrap();
    fs::rename(&replacement, &alias).unwrap();
    for result in [session.refresh(), session.use_disk()] {
        assert_eq!(result.err().unwrap().to_string(), "vault.file_too_large");
    }
    assert_eq!(
        f.core
            .open_standalone_document(wire(&alias))
            .err()
            .unwrap()
            .to_string(),
        "vault.file_too_large"
    );

    let parent = small.parent().unwrap();
    fs::set_permissions(parent, fs::Permissions::from_mode(0o555)).unwrap();
    let ro_alias = f.directory.path().join("readonly.json");
    symlink(&small, &ro_alias).unwrap();
    let read_only = f.open(&ro_alias);
    fs::set_permissions(parent, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(
        read_only.initial().unwrap().read_only_reason.as_deref(),
        Some("readonly.no_write_permission")
    );
}

#[cfg(unix)]
#[test]
fn standalone_save_detects_link_retarget_without_refresh_and_keeps_draft() {
    use std::os::unix::fs::symlink;

    let f = Fixture::new();
    let first = f.write("first/note", "same");
    let second = f.write("second/note", "same");
    let alias = f.directory.path().join("alias.md");
    let incoming = f.directory.path().join("incoming");
    symlink(&first, &alias).unwrap();
    let session = f.open(&alias);
    session.replace(0, 0, "draft ".into()).unwrap();
    symlink(&second, &incoming).unwrap();
    fs::rename(&incoming, &alias).unwrap();
    let update = session.save(String::new(), SaveChoice::Normal).unwrap();
    assert_eq!(update.issue, DocumentIssue::Conflict);
    assert_eq!(update.persistence, DocumentPersistence::RecoveryDraft);
    assert_eq!(fs::read_to_string(&first).unwrap(), "same");
    assert_eq!(fs::read_to_string(&second).unwrap(), "same");
    drop(session);
    let session = f.open(&alias);
    assert_eq!(session.initial().unwrap().issue, DocumentIssue::Recovery);
    assert_eq!(
        session.recover(true).unwrap().text.as_deref(),
        Some("draft same")
    );
}

#[test]
fn standalone_images_resolve_direct_paths_without_building_an_index() {
    let f = Fixture::new();
    let path = f.write("note.md", "![ok](./local.png)\n\n![sub](assets/sub.png)\n\n![[deep_only.png]]\n\n![[Other note]]\n\n![[data.csv]]\n");
    let local = f.write("local.png", []);
    let sub = f.write("assets/sub.png", []);
    f.write("irrelevant/deeper/local.png", []);
    f.write("irrelevant/deeper/deep_only.png", []);
    let session = f.open(&path);
    let blocks = session.media_blocks(700., 15.).unwrap();
    assert_eq!(blocks.len(), 5);
    assert_eq!(blocks[0].image_path, wire(&local.canonicalize().unwrap()));
    assert_eq!(blocks[1].image_path, wire(&sub.canonicalize().unwrap()));
    assert_eq!(blocks[2].image_reason, "image.missing");
    assert_eq!(blocks[3].image_reason, "embed.note");
    assert_eq!(blocks[4].image_reason, "embed.file");
    let metrics = session.attachment_metrics();
    assert_eq!(
        (metrics.builds, metrics.files, metrics.directories),
        (0, 0, 0)
    );
    println!("single-file attachment metrics: builds=0, files=0, directories=0");
}

struct WatchProbe {
    handle: Arc<StandaloneFileWatchHandle>,
    received: mpsc::Receiver<bool>,
    worker: Option<thread::JoinHandle<()>>,
}

impl WatchProbe {
    fn new(f: &Fixture, path: &Path) -> Self {
        let handle = f.core.watch_standalone_file(wire(path)).unwrap();
        let (sender, received) = mpsc::channel();
        let waiter = handle.clone();
        let worker = thread::spawn(move || {
            loop {
                let changed = waiter.wait_for_change();
                if sender.send(changed).is_err() || !changed {
                    break;
                }
            }
        });
        Self {
            handle,
            received,
            worker: Some(worker),
        }
    }

    fn expect_change(&self) {
        assert_eq!(self.received.recv_timeout(Duration::from_secs(5)), Ok(true));
    }

    fn expect_quiet(&self) {
        assert_eq!(
            self.received.recv_timeout(Duration::from_millis(450)),
            Err(mpsc::RecvTimeoutError::Timeout)
        );
    }
}

impl Drop for WatchProbe {
    fn drop(&mut self) {
        self.handle.close();
        self.worker.take().unwrap().join().unwrap();
    }
}

#[test]
fn standalone_watch_reports_only_target_changes_and_close_wakes_waiter() {
    let f = Fixture::new();
    let target = f.write("note.md", "start");
    let sibling = f.write("sibling.md", "");
    let nested = f.write("child/note.md", "");
    let probe = WatchProbe::new(&f, &target);
    assert_eq!(
        probe.handle.canonical_path(),
        wire(&target.canonicalize().unwrap())
    );
    fs::write(sibling, "changed").unwrap();
    fs::write(nested, "changed").unwrap();
    probe.expect_quiet();
    let started = Instant::now();
    fs::write(&target, "updated").unwrap();
    probe.expect_change();
    assert!(started.elapsed() >= Duration::from_millis(100));
    println!(
        "target overwrite notification: {} ms",
        started.elapsed().as_millis()
    );
    probe.expect_quiet();
    fs::rename(f.write("replacement", "replacement"), target).unwrap();
    probe.expect_change();
    probe.expect_quiet();
    let started = Instant::now();
    probe.handle.close();
    probe.handle.close();
    assert_eq!(
        probe.received.recv_timeout(Duration::from_millis(499)),
        Ok(false)
    );
    assert!(started.elapsed() < Duration::from_millis(500));
    println!(
        "watch close and waiter wake: {} ms",
        started.elapsed().as_millis()
    );
}

#[cfg(unix)]
#[test]
fn standalone_watch_follows_an_atomically_retargeted_link() {
    use std::os::unix::fs::symlink;

    let f = Fixture::new();
    let first = f.write("first/note", "first");
    let second = f.write("second/note", "second");
    let link = f.directory.path().join("link.md");
    symlink(&first, &link).unwrap();
    let probe = WatchProbe::new(&f, &link);
    fs::write(&first, "updated target").unwrap();
    probe.expect_change();
    probe.expect_quiet();

    let incoming = f.directory.path().join("incoming");
    symlink(&second, &incoming).unwrap();
    fs::rename(incoming, &link).unwrap();
    probe.expect_change();
    assert_eq!(
        probe.handle.canonical_path(),
        wire(&second.canonicalize().unwrap())
    );
    probe.expect_quiet();
    fs::write(first, "previous target").unwrap();
    probe.expect_quiet();
    fs::write(second, "current target").unwrap();
    probe.expect_change();
}
