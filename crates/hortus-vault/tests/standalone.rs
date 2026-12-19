use hortus_vault::{
    FileKind, MARKDOWN_EXTENSIONS, PLAIN_TEXT_MAX_BYTES, Vault, file_kind, is_markdown_extension,
    note::{WriteFailure, atomic_replace_standalone, read, resolve_standalone_path},
    resolve_vault_relative_path, standalone_file_kind, standalone_syntax_language,
};
use std::fs;
use std::path::Path;

#[test]
fn standalone_classifies_all_extensions_and_honors_size_limit() {
    let base = tempfile::tempdir().unwrap();
    let hidden = base.path().join(".config/hortus");
    fs::create_dir_all(&hidden).unwrap();
    assert_eq!(
        MARKDOWN_EXTENSIONS,
        ["md", "markdown", "mkd", "mdown", "mkdn"]
    );
    for extension in ["md", "markdown", "mkd", "mdown", "MKDN", "MKD"] {
        assert!(is_markdown_extension(extension), "{extension}");
    }
    assert!(!is_markdown_extension("mmd"));
    assert!(!is_markdown_extension("txt"));
    for (extension, kind, syntax) in [
        ("md", FileKind::Markdown, None),
        ("markdown", FileKind::Markdown, None),
        ("mkd", FileKind::Markdown, None),
        ("mdown", FileKind::Markdown, None),
        ("mkdn", FileKind::Markdown, None),
        ("mmd", FileKind::Mermaid, None),
        ("txt", FileKind::PlainText, None),
        ("yaml", FileKind::PlainText, Some("yaml")),
        ("yml", FileKind::PlainText, Some("yaml")),
        ("toml", FileKind::PlainText, Some("toml")),
        ("json", FileKind::PlainText, Some("json")),
        ("csv", FileKind::PlainText, None),
        ("tsv", FileKind::PlainText, None),
    ] {
        for extension in [extension.to_owned(), extension.to_ascii_uppercase()] {
            let path = hidden.join(format!(".file.{extension}"));
            fs::write(&path, []).unwrap();
            assert_eq!(file_kind(&path), None);
            assert_eq!(standalone_file_kind(&path), Some(kind));
            assert_eq!(standalone_syntax_language(&path), syntax);
            let target = resolve_standalone_path(&path).unwrap();
            assert_eq!(target.display_path, path);
            assert_eq!(target.canonical_path, path.canonicalize().unwrap());
            assert_eq!(target.parent_dir, hidden.canonicalize().unwrap());
            assert_eq!(target.kind, kind);
        }
    }
    for name in ["file.png", "file.rs", "file"] {
        let path = hidden.join(name);
        fs::write(&path, []).unwrap();
        assert_eq!(standalone_file_kind(&path), None);
        assert_eq!(standalone_syntax_language(&path), None);
        assert_eq!(
            resolve_standalone_path(&path).unwrap_err().to_string(),
            "document.unsupported_file"
        );
    }
    let file = fs::File::create(hidden.join("config.toml")).unwrap();
    let path = hidden.join("config.toml");
    file.set_len(PLAIN_TEXT_MAX_BYTES).unwrap();
    assert!(resolve_standalone_path(&path).is_ok());
    file.set_len(PLAIN_TEXT_MAX_BYTES + 1).unwrap();
    assert_eq!(
        resolve_standalone_path(&path).unwrap_err().to_string(),
        "vault.file_too_large"
    );
    assert_eq!(
        resolve_standalone_path(&hidden).unwrap_err().to_string(),
        "document.not_file"
    );
    assert_eq!(
        resolve_standalone_path(&hidden.join("absent.md"))
            .unwrap_err()
            .to_string(),
        "document.missing"
    );
}

#[cfg(unix)]
#[test]
fn standalone_resolves_links_using_input_suffix_first() {
    use std::os::unix::fs::symlink;

    let base = tempfile::tempdir().unwrap();
    fs::create_dir(base.path().join("other")).unwrap();
    fs::write(base.path().join("actual.md"), []).unwrap();
    fs::write(base.path().join("other/no-extension"), []).unwrap();
    fs::write(base.path().join("other/test.toml"), []).unwrap();
    for (input, destination, kind) in [
        ("link.md", "actual.md", FileKind::Markdown),
        ("alias.mkd", "actual.md", FileKind::Markdown),
        ("alias.MDOWN", "actual.md", FileKind::Markdown),
        ("alias.mkdn", "actual.md", FileKind::Markdown),
        ("link-no-extension", "other/test.toml", FileKind::PlainText),
        ("link.rs", "other/test.toml", FileKind::PlainText),
        ("plain.md", "other/no-extension", FileKind::Markdown),
        ("override.mmd", "other/test.toml", FileKind::Mermaid),
    ] {
        let input = base.path().join(input);
        symlink(destination, &input).unwrap();
        let target = resolve_standalone_path(&input).unwrap();
        assert_eq!(target.kind, kind);
        assert_eq!(target.display_path, input);
        assert_eq!(
            target.canonical_path,
            base.path().join(destination).canonicalize().unwrap()
        );
    }
    for (destination, error) in [
        ("other", "document.not_file"),
        ("missing", "document.missing"),
    ] {
        let link = base.path().join(format!("{destination}.md"));
        symlink(destination, &link).unwrap();
        assert_eq!(
            resolve_standalone_path(&link).unwrap_err().to_string(),
            error
        );
    }
}

#[test]
fn vault_routes_only_visible_regular_supported_files() {
    let base = tempfile::tempdir().unwrap();
    let root = base.path().join("vault");
    let outside = base.path().join("outside.md");
    fs::write(&outside, []).unwrap();
    for directory in ["nested", ".obsidian", "node_modules"] {
        fs::create_dir_all(root.join(directory)).unwrap();
    }
    for name in [
        "note.md",
        "nested/config.YML",
        ".obsidian/app.json",
        ".hidden.md",
        "node_modules/ignore.md",
        "bad.png",
    ] {
        fs::write(root.join(name), []).unwrap();
    }
    fs::File::create(root.join("oversize.txt"))
        .unwrap()
        .set_len(PLAIN_TEXT_MAX_BYTES + 1)
        .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink(&outside, root.join("external.md")).unwrap();
        symlink("note.md", root.join("internal.md")).unwrap();
        symlink("nested", root.join("internal-dir")).unwrap();
        for name in ["external.md", "internal.md", "internal-dir/config.YML"] {
            assert_eq!(resolve_vault_relative_path(&root, root.join(name)), None);
        }
        let alias = base.path().join("vault-alias");
        symlink(&root, &alias).unwrap();
        assert_eq!(
            resolve_vault_relative_path(&root, alias.join("nested/config.YML")).as_deref(),
            Some("nested/config.YML")
        );
        assert_eq!(
            resolve_vault_relative_path(&root, alias.join("internal-dir/config.YML")),
            None
        );
    }
    for name in ["note.md", "nested/config.YML"] {
        assert_eq!(
            resolve_vault_relative_path(&root, root.join(name)).as_deref(),
            Some(name)
        );
    }
    for name in [
        ".obsidian/app.json",
        ".hidden.md",
        "node_modules/ignore.md",
        "oversize.txt",
        "bad.png",
        "nested",
        "",
    ] {
        assert_eq!(
            resolve_vault_relative_path(&root, root.join(name)),
            None,
            "{name}"
        );
    }
    assert_eq!(resolve_vault_relative_path(&root, outside), None);
    assert_eq!(file_kind(".hidden.md"), None);
    let vault = Vault::open(&root).unwrap();
    let mut entries = Vec::new();
    loop {
        let batches = vault.wait_for_batches();
        assert!(!batches.is_empty());
        let complete = batches.iter().any(|batch| batch.scan_complete);
        entries.extend(
            batches
                .into_iter()
                .flat_map(|batch| batch.upserted)
                .map(|entry| entry.path),
        );
        if complete {
            break;
        }
    }
    entries.sort();
    assert_eq!(entries, ["nested", "nested/config.YML", "note.md"]);
}

#[cfg(unix)]
#[test]
fn standalone_replace_falls_back_from_read_only_staging_and_keeps_permissions() {
    use std::os::unix::fs::PermissionsExt;

    let base = tempfile::tempdir().unwrap();
    let staging = tempfile::tempdir().unwrap();
    fs::set_permissions(staging.path(), fs::Permissions::from_mode(0o555)).unwrap();
    let path = base.path().join("note.md");
    fs::write(&path, "before").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
    let baseline = read(&path).unwrap().unwrap();
    let outcome =
        atomic_replace_standalone(&path, b"after", Some(&baseline), Some(staging.path()), None);
    fs::set_permissions(staging.path(), fs::Permissions::from_mode(0o700)).unwrap();
    outcome.unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"after");
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o640
    );
    assert_no_staging_files(base.path());
    assert_no_staging_files(staging.path());
}

fn assert_no_staging_files(directory: &Path) {
    assert!(fs::read_dir(directory).unwrap().all(|entry| {
        !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".hortus-save-")
    }));
}

#[test]
fn standalone_replace_rechecks_baseline_and_publishes_new_files_exclusively() {
    let base = tempfile::tempdir().unwrap();
    let staging = tempfile::tempdir().unwrap();
    let path = base.path().join("note.md");
    fs::write(&path, "before").unwrap();
    let baseline = read(&path).unwrap().unwrap();
    fs::write(&path, "external").unwrap();
    for version in [None, Some(&baseline)] {
        assert!(matches!(
            atomic_replace_standalone(&path, b"mine", version, Some(staging.path()), None),
            Err(WriteFailure::Changed)
        ));
        assert_eq!(fs::read(&path).unwrap(), b"external");
    }
    fs::remove_file(&path).unwrap();
    assert!(matches!(
        atomic_replace_standalone(&path, b"mine", Some(&baseline), None, None),
        Err(WriteFailure::Missing)
    ));
    atomic_replace_standalone(&path, b"mine", None, Some(staging.path()), None).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"mine");
    assert_no_staging_files(base.path());
    assert_no_staging_files(staging.path());
}

#[cfg(target_os = "linux")]
#[test]
fn standalone_replace_falls_back_from_another_filesystem() {
    use std::os::unix::fs::MetadataExt;

    let base = tempfile::tempdir().unwrap();
    let Ok(staging) = tempfile::tempdir_in("/dev/shm") else {
        eprintln!("skip: /dev/shm is unavailable for a cross-device staging test");
        return;
    };
    let device = |path| fs::metadata(path).unwrap().dev();
    if device(base.path()) == device(staging.path()) {
        eprintln!("skip: temporary directory and /dev/shm are on the same filesystem");
        return;
    }
    let path = base.path().join("note.md");
    fs::write(&path, "before").unwrap();
    let baseline = read(&path).unwrap().unwrap();
    atomic_replace_standalone(&path, b"after", Some(&baseline), Some(staging.path()), None)
        .unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"after");
    assert_no_staging_files(base.path());
    assert_no_staging_files(staging.path());
}
