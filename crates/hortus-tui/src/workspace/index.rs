// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Folder scanning, search/knowledge indexes, shared Markdown outline, and wikilink jumps.

use crate::doc::staging::DirIdentity;
use crate::doc::utf16_to_source_pos;
use crate::i18n::{Key, tr};
use crate::workspace::{LeftTab, TabKind, Workspace, WorkspaceScope};
use hortus_document::DocumentKind;
use hortus_links::{KnowledgeIndex, LinkResolution};
use hortus_search::SearchIndex;
use hortus_vault::note::Format;
use hortus_vault::{
    FileKind, PLAIN_TEXT_SEARCH_MAX_BYTES, Vault, compare_names, file_kind, is_knowledge_note,
};
use std::collections::VecDeque;
use std::io;
use std::path::{Path, PathBuf};

pub(crate) const SYNC_INDEX_LIMIT: usize = 512;
pub(crate) const INDEX_IDLE_CHUNK: usize = 64;

#[derive(Clone, Debug)]
pub struct SearchHitItem {
    pub path: String,
    pub count: u32,
    pub line: usize,
    pub snippet: String,
}

#[derive(Clone, Debug)]
pub struct TagItem {
    pub tag: String,
    pub raw: String,
    pub count: usize,
}

#[derive(Clone, Debug)]
pub struct OutlineItem {
    pub level: u8,
    pub title: String,
    pub line: usize,
}

#[derive(Clone, Debug)]
pub struct BacklinkItem {
    pub source: String,
    pub line: usize,
    pub snippet: String,
}

impl Workspace {
    pub fn update_search_hits(&mut self) {
        let q = self.search_query.as_str().trim();
        if q.is_empty() {
            self.search_hits.clear();
            self.left_selected = 0;
            return;
        }
        self.flush_pending_index();
        let q = self.search_query.as_str().trim();
        let mut hits = Vec::new();
        for res in self.search_index.search(q, 2) {
            let full_text = self.search_index.text(&res.path).unwrap_or("");
            let (line, snippet) = if let Some(first) = res.matches.first() {
                let pos = utf16_to_source_pos(full_text, first.start as usize);
                (pos.line, first.snippet.replace('\n', " "))
            } else {
                (0, res.title)
            };
            hits.push(SearchHitItem {
                path: res.path,
                count: res.count,
                line,
                snippet,
            });
        }
        self.search_hits = hits;
        if self.left_selected >= self.search_hits.len() {
            self.left_selected = 0;
        }
    }

    pub fn tags(&self) -> Vec<TagItem> {
        self.knowledge_index
            .tags()
            .into_iter()
            .map(|t| TagItem {
                tag: t.tag,
                raw: t.raw,
                count: t.count,
            })
            .collect()
    }

    pub fn toggle_tag_filter(&mut self, tag: &str) {
        if self.active_tag_filter.as_deref() == Some(tag) {
            self.active_tag_filter = None;
            self.active_tag_raw = None;
        } else {
            self.active_tag_raw = self
                .tags()
                .into_iter()
                .find(|t| t.tag == tag)
                .map(|t| t.raw)
                .or_else(|| Some(tag.to_owned()));
            self.active_tag_filter = Some(tag.to_owned());
        }
        self.left_tab = LeftTab::Files;
        self.left_selected = 0;
    }

    pub fn index_next_batch(&mut self, max_files: usize) -> usize {
        if max_files == 0 || self.pending_index_files.is_empty() {
            return 0;
        }
        let (Some(root), root_id) = (
            self.folder_root().map(Path::to_path_buf),
            self.folder_root_id(),
        ) else {
            self.pending_index_files.clear();
            return 0;
        };
        let mut processed = 0usize;
        while processed < max_files {
            let Some(rel) = self.pending_index_files.pop_front() else {
                break;
            };
            if crate::doc::staging::verify_vault_root(&root, root_id).is_err() {
                self.pending_index_files.clear();
                break;
            }
            if let Ok(full) = hortus_vault::note::note_path(&root, &rel)
                && let Ok(bytes) = crate::doc::staging::read_file_nofollow_bounded_limit(
                    &full,
                    PLAIN_TEXT_SEARCH_MAX_BYTES,
                )
            {
                let (_, text, _) = Format::decode(&bytes);
                upsert_indexes(
                    &mut self.search_index,
                    &mut self.knowledge_index,
                    &rel,
                    &text,
                );
            }
            processed += 1;
        }
        processed
    }

    pub fn flush_pending_index(&mut self) {
        let remaining = self.pending_index_files.len();
        if remaining > 0 {
            self.index_next_batch(remaining);
        }
    }

    pub(crate) fn rescan_folder_after_disk_change(&mut self) -> Option<PathBuf> {
        let (root, root_id) = match &self.scope {
            WorkspaceScope::Folder { root, root_id, .. } => (root.clone(), *root_id),
            WorkspaceScope::Standalone { .. } => return None,
        };
        let scan = scan_folder_and_index_with_identity(&root, Some(root_id)).ok()?;
        let scanned_root = scan.root;
        if let WorkspaceScope::Folder {
            root: scope_root,
            root_id: scope_root_id,
            files: scope_files,
        } = &mut self.scope
        {
            *scope_root = scanned_root.clone();
            *scope_root_id = scan.root_id;
            *scope_files = scan.files;
        }
        self.search_index = scan.search_index;
        self.knowledge_index = scan.knowledge_index;
        self.pending_index_files = scan.pending_index_files;
        self.folder_dirs = scan.dirs;
        if self.left_tab == LeftTab::Tags {
            self.flush_pending_index();
        }
        self.update_search_hits();
        self.clamp_left_selected();
        self.clamp_right_selected();
        Some(scanned_root)
    }

    pub fn outline_items(&self) -> Vec<OutlineItem> {
        let tab = self.active_tab_ref();
        let parsed = tab.session.parsed();
        let is_toml = matches!(
            tab.kind,
            TabKind::ConfigToml { .. } | TabKind::CustomThemeToml { .. }
        ) || tab.display_name.to_ascii_lowercase().ends_with(".toml");
        if is_toml {
            extract_toml_outline(&parsed.text)
        } else {
            parsed.outline.clone().unwrap_or_default()
        }
    }

    pub fn backlinks(&self) -> Vec<BacklinkItem> {
        let TabKind::VaultNote { rel_path } = &self.active_tab_ref().kind else {
            return Vec::new();
        };
        if rel_path.is_empty() {
            return Vec::new();
        }
        self.knowledge_index
            .backlinks(rel_path)
            .unwrap_or_default()
            .into_iter()
            .map(|b| BacklinkItem {
                source: b.source,
                line: b.line.saturating_sub(1),
                snippet: b.context.replace('\n', " "),
            })
            .collect()
    }

    pub fn follow_wikilink_at(&mut self, byte_offset: usize) -> bool {
        if !self.is_folder() {
            return false;
        }
        self.flush_pending_index();
        let TabKind::VaultNote { rel_path } = &self.active_tab_ref().kind else {
            return false;
        };
        let source_rel = rel_path.clone();
        let text = self.active_session().text();
        let parsed = hortus_links::parse_note_kind(
            &text,
            self.active_session().kind == DocumentKind::Mermaid,
        );
        let Some(link) = parsed
            .links
            .iter()
            .find(|l| byte_offset >= l.start && byte_offset < l.end)
        else {
            return false;
        };
        match self.knowledge_index.resolve(&source_rel, &link.raw_target) {
            LinkResolution::Note(target_rel) => {
                let target_line = link.heading.as_deref().and_then(|heading| {
                    if let Some(open_tab) = self.tabs.iter().find(|t| {
                        matches!(&t.kind, TabKind::VaultNote { rel_path } if rel_path == &target_rel)
                    }) && let Some(outline) = open_tab.session.parsed().outline.as_ref()
                    {
                        let needle = heading.trim().to_lowercase();
                        return outline
                            .iter()
                            .find(|item| item.title.to_lowercase() == needle)
                            .map(|item| item.line);
                    }
                    let target_text = self.knowledge_index.text(&target_rel)?;
                    find_heading_line(target_text, heading)
                });
                match self.open_note_tab(&target_rel, target_line) {
                    Ok(()) => true,
                    Err(err) => {
                        self.toast = Some(tr(self.lang, open_error_key(&err)).to_owned());
                        true
                    }
                }
            }
            LinkResolution::Ambiguous(_) => {
                self.toast = Some(tr(self.lang, Key::StatusLinkAmbiguous).to_owned());
                true
            }
            LinkResolution::Broken => {
                self.toast = Some(tr(self.lang, Key::StatusLinkBroken).to_owned());
                true
            }
            LinkResolution::Attachment => false,
        }
    }
}

pub(crate) struct FolderScanResult {
    pub root: PathBuf,
    pub root_id: DirIdentity,
    pub files: Vec<String>,
    pub dirs: Vec<String>,
    pub search_index: SearchIndex,
    pub knowledge_index: KnowledgeIndex,
    pub pending_index_files: VecDeque<String>,
}

pub(crate) fn open_error_key(err: &io::Error) -> Key {
    match err.to_string().as_str() {
        "vault.file_too_large" => Key::StatusFileTooLarge,
        "note.symlink" | "vault.symlink_unsupported" => Key::StatusOpenSymlink,
        _ if err.kind() == io::ErrorKind::NotFound => Key::StatusOpenNotFound,
        _ if err.kind() == io::ErrorKind::PermissionDenied => Key::StatusPermissionDenied,
        _ => Key::StatusOpenFailed,
    }
}

pub(crate) fn sort_folder_files(files: &mut Vec<String>) {
    files.sort_by(|a, b| {
        let rank = |p: &str| match file_kind(p) {
            Some(FileKind::Markdown) => 0u8,
            Some(FileKind::Mermaid) => 1u8,
            _ => 2u8,
        };
        rank(a).cmp(&rank(b)).then_with(|| compare_names(a, b))
    });
    files.dedup();
}

pub(crate) fn scan_folder_and_index_with_identity(
    dir: &Path,
    expected_id: Option<DirIdentity>,
) -> io::Result<FolderScanResult> {
    let (scan, watcher) = scan_folder_and_index_inner(dir, expected_id, false)?;
    drop(watcher);
    Ok(scan)
}

pub(crate) fn scan_folder_and_index_with_watcher(
    dir: &Path,
    expected_id: Option<DirIdentity>,
) -> io::Result<(
    FolderScanResult,
    Option<crate::workspace::watcher::FolderWatcher>,
)> {
    scan_folder_and_index_inner(dir, expected_id, true)
}

fn scan_folder_and_index_inner(
    dir: &Path,
    expected_id: Option<DirIdentity>,
    keep_watcher: bool,
) -> io::Result<(
    FolderScanResult,
    Option<crate::workspace::watcher::FolderWatcher>,
)> {
    let initial_id = crate::doc::staging::verify_vault_root(dir, expected_id)?;
    let vault = Vault::open(dir)?;
    let root = vault.root().to_path_buf();
    let root_id = crate::doc::staging::verify_vault_root(&root, Some(initial_id))?;
    let mut files = Vec::new();
    let mut dirs = Vec::new();
    loop {
        let batches = vault.wait_for_batches();
        if batches.is_empty() {
            break;
        }
        let mut done = false;
        for batch in batches {
            for entry in batch.upserted {
                if entry.directory {
                    if !entry.path.is_empty() {
                        dirs.push(entry.path);
                    }
                } else if file_kind(&entry.path).is_some() {
                    files.push(entry.path);
                }
            }
            if batch.scan_complete {
                done = true;
            }
        }
        if done {
            break;
        }
    }
    let watcher = if keep_watcher {
        crate::workspace::watcher::FolderWatcher::spawn(vault).ok()
    } else {
        vault.close();
        drop(vault);
        None
    };

    sort_folder_files(&mut files);
    crate::workspace::file_tree::sort_folder_dirs(&mut dirs);

    let mut search_index = SearchIndex::new();
    let mut knowledge_index = KnowledgeIndex::new();
    let sync_end = files.len().min(SYNC_INDEX_LIMIT);
    for rel in &files[..sync_end] {
        crate::doc::staging::verify_vault_root(&root, Some(root_id))?;
        let Ok(full) = hortus_vault::note::note_path(&root, rel) else {
            continue;
        };
        let Ok(bytes) = crate::doc::staging::read_file_nofollow_bounded_limit(
            &full,
            PLAIN_TEXT_SEARCH_MAX_BYTES,
        ) else {
            continue;
        };
        let (_, text, _) = Format::decode(&bytes);
        upsert_indexes(&mut search_index, &mut knowledge_index, rel, &text);
    }
    let pending_index_files: VecDeque<String> = files[sync_end..].iter().cloned().collect();
    Ok((
        FolderScanResult {
            root,
            root_id,
            files,
            dirs,
            search_index,
            knowledge_index,
            pending_index_files,
        },
        watcher,
    ))
}

pub(crate) fn upsert_indexes(
    search_index: &mut SearchIndex,
    knowledge_index: &mut KnowledgeIndex,
    rel_path: &str,
    text: &str,
) {
    if is_knowledge_note(rel_path) {
        search_index.upsert(rel_path, text);
        knowledge_index.upsert(rel_path, text);
    } else {
        search_index.upsert_plain_text(rel_path, text);
        knowledge_index.remove(rel_path);
    }
}

fn extract_toml_outline(text: &str) -> Vec<OutlineItem> {
    let mut items = Vec::new();
    for (line_idx, raw) in text.split('\n').enumerate() {
        let trimmed = raw.trim();
        if trimmed.starts_with("[[")
            && let Some(end) = trimmed.find("]]")
            && end > 2
        {
            items.push(OutlineItem {
                level: 2,
                title: trimmed[..end + 2].to_owned(),
                line: line_idx,
            });
        } else if trimmed.starts_with('[')
            && let Some(end) = trimmed.find(']')
            && end > 1
        {
            items.push(OutlineItem {
                level: 1,
                title: trimmed[..end + 1].to_owned(),
                line: line_idx,
            });
        }
    }
    items
}

fn find_heading_line(text: &str, wanted: &str) -> Option<usize> {
    let needle = wanted.trim().to_lowercase();
    let (byte_starts, u16_starts, _) = crate::doc::cache::compute_line_starts(text);
    hortus_document::outline::parse(text)
        .into_iter()
        .find(|h| h.title.to_lowercase() == needle)
        .map(|h| {
            crate::doc::cache::utf16_to_source_pos_with_starts(
                text,
                &byte_starts,
                &u16_starts,
                h.start,
            )
            .line
        })
}
