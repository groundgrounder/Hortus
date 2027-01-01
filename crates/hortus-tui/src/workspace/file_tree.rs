// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Collapsible directory tree projection and safe `hortus-vault` file operations.

use crate::doc::staging::verify_vault_root;
use crate::i18n::{Key, format_created_folder, format_created_note, format_renamed_entry, tr};
use crate::ui::SelectableList;
use crate::workspace::index::{sort_folder_files, upsert_indexes};
use crate::workspace::{FocusPane, LeftTab, TabKind, Workspace, WorkspaceScope};
use hortus_vault::{Vault, compare_names, file_kind};
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileTreeRow {
    Dir {
        rel_path: String,
        name: String,
        depth: usize,
        collapsed: bool,
    },
    File {
        rel_path: String,
        name: String,
        depth: usize,
    },
}

impl FileTreeRow {
    pub fn rel_path(&self) -> &str {
        match self {
            Self::Dir { rel_path, .. } | Self::File { rel_path, .. } => rel_path,
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Self::Dir { name, .. } | Self::File { name, .. } => name,
        }
    }

    pub fn depth(&self) -> usize {
        match self {
            Self::Dir { depth, .. } | Self::File { depth, .. } => *depth,
        }
    }

    pub fn is_dir(&self) -> bool {
        matches!(self, Self::Dir { .. })
    }

    pub fn parent_dir(&self) -> String {
        parent_rel(self.rel_path())
    }
}

pub(crate) fn parent_rel(rel: &str) -> String {
    match rel.rsplit_once('/') {
        Some((parent, _)) => parent.to_owned(),
        None => String::new(),
    }
}

fn leaf_name(rel: &str) -> &str {
    rel.rsplit('/').next().unwrap_or(rel)
}

#[derive(Default)]
struct DirNode {
    dirs: BTreeMap<String, DirNode>,
    files: Vec<(String, String)>, // (leaf, full_rel_path)
}

impl DirNode {
    fn ensure_dir(&mut self, parts: &[&str]) -> &mut Self {
        let mut node = self;
        for &part in parts {
            node = node.dirs.entry(part.to_owned()).or_default();
        }
        node
    }

    fn emit(
        &self,
        prefix: &str,
        depth: usize,
        collapsed: &BTreeSet<String>,
        out: &mut Vec<FileTreeRow>,
    ) {
        let mut dir_names: Vec<&String> = self.dirs.keys().collect();
        dir_names.sort_by(|a, b| compare_names(a, b));
        for name in dir_names {
            let rel_path = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            let is_collapsed = collapsed.contains(&rel_path);
            out.push(FileTreeRow::Dir {
                rel_path: rel_path.clone(),
                name: name.clone(),
                depth,
                collapsed: is_collapsed,
            });
            if !is_collapsed {
                self.dirs[name].emit(&rel_path, depth + 1, collapsed, out);
            }
        }
        let mut files = self.files.clone();
        files.sort_by(|a, b| compare_names(&a.0, &b.0).then_with(|| compare_names(&a.1, &b.1)));
        for (name, rel_path) in files {
            out.push(FileTreeRow::File {
                rel_path,
                name,
                depth,
            });
        }
    }
}

/// Builds a deterministic collapsible tree from relative note paths and optional directories.
pub fn build_file_tree_rows(
    files: &[String],
    dirs: &[String],
    collapsed: &BTreeSet<String>,
    include_empty_dirs: bool,
) -> Vec<FileTreeRow> {
    let mut root = DirNode::default();
    if include_empty_dirs {
        for dir in dirs {
            let trimmed = dir.trim_matches('/');
            if trimmed.is_empty() {
                continue;
            }
            let parts: Vec<&str> = trimmed.split('/').filter(|p| !p.is_empty()).collect();
            if !parts.is_empty() {
                root.ensure_dir(&parts);
            }
        }
    }
    for rel in files {
        let trimmed = rel.trim_matches('/');
        if trimmed.is_empty() {
            continue;
        }
        let parts: Vec<&str> = trimmed.split('/').filter(|p| !p.is_empty()).collect();
        if let Some((leaf, parents)) = parts.split_last() {
            let node = root.ensure_dir(parents);
            node.files.push(((*leaf).to_owned(), trimmed.to_owned()));
        }
    }
    let mut out = Vec::new();
    root.emit("", 0, collapsed, &mut out);
    out
}

pub(crate) fn vault_op_error_key(err: &io::Error) -> Key {
    match err.to_string().as_str() {
        "vault.already_exists" => Key::StatusAlreadyExists,
        "vault.invalid_name" | "vault.invalid_path" => Key::StatusNameInvalid,
        "vault.not_found" => Key::StatusOpenNotFound,
        "vault.file_too_large" => Key::StatusFileTooLarge,
        "note.symlink" | "vault.symlink_unsupported" => Key::StatusOpenSymlink,
        _ if err.kind() == io::ErrorKind::PermissionDenied => Key::StatusPermissionDenied,
        _ if err.kind() == io::ErrorKind::AlreadyExists => Key::StatusAlreadyExists,
        _ if err.kind() == io::ErrorKind::NotFound => Key::StatusOpenNotFound,
        _ => Key::StatusSaveFailed,
    }
}

pub(crate) fn sort_folder_dirs(dirs: &mut Vec<String>) {
    dirs.sort_by(|a, b| compare_names(a, b));
    dirs.dedup();
}

impl Workspace {
    pub fn file_tree_rows(&self) -> Vec<FileTreeRow> {
        let files = self.filtered_files();
        let include_empty_dirs = self.active_tag_filter.is_none();
        build_file_tree_rows(
            &files,
            &self.folder_dirs,
            &self.collapsed_dirs,
            include_empty_dirs,
        )
    }

    pub fn toggle_dir_collapsed(&mut self, rel_path: &str) {
        if self.collapsed_dirs.contains(rel_path) {
            self.collapsed_dirs.remove(rel_path);
        } else {
            self.collapsed_dirs.insert(rel_path.to_owned());
        }
        let len = self.file_tree_rows().len();
        SelectableList::clamp(&mut self.left_selected, len);
    }

    pub fn collapse_or_jump_parent(&mut self) {
        let rows = self.file_tree_rows();
        let Some(row) = rows.get(self.left_selected).cloned() else {
            return;
        };
        match row {
            FileTreeRow::Dir {
                rel_path,
                collapsed: false,
                ..
            } => {
                self.collapsed_dirs.insert(rel_path);
                let len = self.file_tree_rows().len();
                SelectableList::clamp(&mut self.left_selected, len);
            }
            _ => {
                let parent = row.parent_dir();
                if !parent.is_empty()
                    && let Some(pos) = rows
                        .iter()
                        .position(|r| r.is_dir() && r.rel_path() == parent)
                {
                    self.left_selected = pos;
                }
            }
        }
    }

    pub fn expand_or_open_tree_row(&mut self) {
        let rows = self.file_tree_rows();
        let Some(row) = rows.get(self.left_selected).cloned() else {
            return;
        };
        match row {
            FileTreeRow::Dir {
                rel_path,
                collapsed: true,
                ..
            } => {
                self.collapsed_dirs.remove(&rel_path);
                let len = self.file_tree_rows().len();
                SelectableList::clamp(&mut self.left_selected, len);
            }
            FileTreeRow::Dir { .. } => {
                let len = rows.len();
                SelectableList::move_down(&mut self.left_selected, len);
            }
            FileTreeRow::File { rel_path, .. } => {
                if let Err(err) = self.open_note_tab(&rel_path, None) {
                    self.toast = Some(
                        tr(self.lang, crate::workspace::index::open_error_key(&err)).to_owned(),
                    );
                }
            }
        }
    }

    pub fn clear_tag_filter(&mut self) {
        self.active_tag_filter = None;
        self.active_tag_raw = None;
        self.left_selected = 0;
        let len = match self.left_tab {
            LeftTab::Files => self.file_tree_rows().len(),
            LeftTab::Search => self.search_hits.len(),
            LeftTab::Tags => self.tags().len(),
        };
        SelectableList::clamp(&mut self.left_selected, len);
    }

    pub fn selected_dir_target(&self) -> String {
        if self.left_tab == LeftTab::Files
            && let Some(row) = self.file_tree_rows().get(self.left_selected)
        {
            return match row {
                FileTreeRow::Dir { rel_path, .. } => rel_path.clone(),
                FileTreeRow::File { rel_path, .. } => parent_rel(rel_path),
            };
        }
        match &self.active_tab_ref().kind {
            TabKind::VaultNote { rel_path } if !rel_path.is_empty() => parent_rel(rel_path),
            _ => String::new(),
        }
    }

    pub fn create_note_in_folder(&mut self, parent: &str, name: &str) -> io::Result<String> {
        let (Some(root), root_id) = (
            self.folder_root().map(Path::to_path_buf),
            self.folder_root_id(),
        ) else {
            return Err(io::Error::other("vault.not_found"));
        };
        let checked_id = verify_vault_root(&root, root_id)?;
        let vault = Vault::open(&root)?;
        let entry = vault.create_note(parent, name);
        vault.close();
        drop(vault);
        let entry = entry?;
        let rel = entry.path;

        if file_kind(&rel).is_some()
            && let WorkspaceScope::Folder { files, .. } = &mut self.scope
            && !files.iter().any(|f| f == &rel)
        {
            files.push(rel.clone());
            sort_folder_files(files);
        }
        let mut anc = parent_rel(&rel);
        while !anc.is_empty() {
            self.collapsed_dirs.remove(&anc);
            if !self.folder_dirs.iter().any(|d| d == &anc) {
                self.folder_dirs.push(anc.clone());
            }
            anc = parent_rel(&anc);
        }
        sort_folder_dirs(&mut self.folder_dirs);
        upsert_indexes(&mut self.search_index, &mut self.knowledge_index, &rel, "");
        // Replace placeholder empty-folder tab when creating the first note.
        let replacing_empty = self.tabs.len() == 1
            && matches!(&self.tabs[0].kind, TabKind::VaultNote { rel_path } if rel_path.is_empty());
        if replacing_empty {
            let mode = self.default_note_mode();
            let session = crate::doc::session::DocSession::open_folder_file_with_identity(
                &root,
                Some(checked_id),
                &rel,
                mode,
            )?;
            let tab = &mut self.tabs[0];
            tab.kind = TabKind::VaultNote {
                rel_path: rel.clone(),
            };
            tab.display_name = rel.clone();
            tab.session = session;
            self.active_tab = 0;
            self.focus = FocusPane::Center;
        } else {
            self.open_note_tab(&rel, None)?;
        }
        if let Some(pos) = self
            .file_tree_rows()
            .iter()
            .position(|r| r.rel_path() == rel)
        {
            self.left_selected = pos;
        }
        if self.history_session_id.is_some() {
            self.history_coord.changes_dirty = true;
        }
        self.rebuild_quick_open_entries();
        self.toast = Some(format_created_note(self.lang, leaf_name(&rel)));
        Ok(rel)
    }

    pub fn create_folder_in_folder(&mut self, parent: &str, name: &str) -> io::Result<String> {
        let (Some(root), root_id) = (
            self.folder_root().map(Path::to_path_buf),
            self.folder_root_id(),
        ) else {
            return Err(io::Error::other("vault.not_found"));
        };
        verify_vault_root(&root, root_id)?;
        let vault = Vault::open(&root)?;
        let entry = vault.create_folder(parent, name);
        vault.close();
        drop(vault);
        let entry = entry?;
        let rel = entry.path;

        if !self.folder_dirs.iter().any(|d| d == &rel) {
            self.folder_dirs.push(rel.clone());
        }
        let mut anc = parent_rel(&rel);
        while !anc.is_empty() {
            self.collapsed_dirs.remove(&anc);
            if !self.folder_dirs.iter().any(|d| d == &anc) {
                self.folder_dirs.push(anc.clone());
            }
            anc = parent_rel(&anc);
        }
        sort_folder_dirs(&mut self.folder_dirs);
        self.left_tab = LeftTab::Files;
        if let Some(pos) = self
            .file_tree_rows()
            .iter()
            .position(|r| r.is_dir() && r.rel_path() == rel)
        {
            self.left_selected = pos;
        }
        self.toast = Some(format_created_folder(self.lang, leaf_name(&rel)));
        Ok(rel)
    }

    pub fn rename_entry_in_folder(&mut self, old_rel: &str, new_name: &str) -> io::Result<String> {
        let (Some(root), root_id) = (
            self.folder_root().map(Path::to_path_buf),
            self.folder_root_id(),
        ) else {
            return Err(io::Error::other("vault.not_found"));
        };
        let verified_id = verify_vault_root(&root, root_id)?;
        let vault = Vault::open(&root)?;
        let entry = vault.rename_entry(old_rel, new_name);
        vault.close();
        drop(vault);
        let entry = entry?;
        let new_rel = entry.path;
        let is_dir = entry.directory;
        if new_rel == old_rel {
            return Ok(new_rel);
        }

        let old_prefix = format!("{old_rel}/");
        let new_prefix = format!("{new_rel}/");
        let map_path = |p: &str| -> Option<String> {
            if !is_dir {
                (p == old_rel).then(|| new_rel.clone())
            } else if p == old_rel {
                Some(new_rel.clone())
            } else {
                p.strip_prefix(&old_prefix)
                    .map(|tail| format!("{new_prefix}{tail}"))
            }
        };

        for tab in &mut self.tabs {
            let new_tab_rel = match &tab.kind {
                TabKind::VaultNote { rel_path } => map_path(rel_path),
                _ => None,
            };
            if let Some(mapped) = new_tab_rel {
                tab.kind = TabKind::VaultNote {
                    rel_path: mapped.clone(),
                };
                tab.display_name = mapped.clone();
                tab.session
                    .retarget_folder_file_with_identity(root.clone(), verified_id, &mapped);
            }
        }
        if let WorkspaceScope::Folder { files, .. } = &mut self.scope {
            for f in files.iter_mut() {
                if let Some(mapped) = map_path(f) {
                    *f = mapped;
                }
            }
            sort_folder_files(files);
        }
        for d in &mut self.folder_dirs {
            if let Some(mapped) = map_path(d) {
                *d = mapped;
            }
        }
        sort_folder_dirs(&mut self.folder_dirs);
        let updated_collapsed: BTreeSet<String> = self
            .collapsed_dirs
            .iter()
            .map(|d| map_path(d).unwrap_or_else(|| d.clone()))
            .collect();
        self.collapsed_dirs = updated_collapsed;

        // Re-index renamed paths cleanly.
        let _ = self.rescan_folder_after_disk_change();
        if let Some(pos) = self
            .file_tree_rows()
            .iter()
            .position(|r| r.rel_path() == new_rel)
        {
            self.left_selected = pos;
        }
        if self.history_session_id.is_some() {
            self.history_coord.changes_dirty = true;
        }
        self.rebuild_quick_open_entries();
        self.toast = Some(format_renamed_entry(self.lang, leaf_name(&new_rel)));
        Ok(new_rel)
    }

    /// Resolves the canonical target path for a folder-switch candidate, rejecting missing/non-dir.
    pub(crate) fn validate_switch_target(raw: &str) -> io::Result<PathBuf> {
        let expanded = crate::workspace::startup::expand_tilde(raw);
        let abs = std::path::absolute(&expanded)?;
        let canon = std::fs::canonicalize(&abs)?;
        let meta = std::fs::symlink_metadata(&canon)?;
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err(io::Error::other("vault.not_dir"));
        }
        Ok(canon)
    }
}
