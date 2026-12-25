//! 文档会话负责增量镜像与保存状态，平台只提交原生编辑范围和用户的冲突选择。
use crate::{CoreError, WorkspaceCore};
use hortus_document::{
    Document, DocumentKind,
    reading::{Model, Run},
};
use hortus_vault::{
    FileKind as VaultFileKind, PLAIN_TEXT_MAX_BYTES,
    note::{self, DiskVersion, Format, Recovery, WriteFailure},
};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;
use std::{fs, io};

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum DocumentIssue {
    None,
    Conflict,
    Missing,
    SaveFailed,
    Recovery,
}

/// 关闭与退出放行的依据：最新正文至少有一份已经落盘的副本。
#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum DocumentPersistence {
    /// 正文已写入笔记文件，且没有未保存的输入。
    Persisted,
    /// 最新正文写在恢复稿里（笔记处于冲突、只读、缺失或组合输入等状态）。
    RecoveryDraft,
    /// 最新正文只存在于内存，放弃退出或关闭会丢失。
    Unsaved,
}

const FULL_READING_MODEL: u64 = u64::MAX;
const EMPTY_READING_DELTA: u64 = u64::MAX - 1;

#[cfg(test)]
thread_local! {
    static INJECT_CORE_PANIC: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn reading_model_is_compact(model: &Model) -> bool {
    model.blocks.iter().all(|block| {
        block.source.start <= u32::MAX as usize
            && block.source.len() <= u32::MAX as usize
            && block.content.display_len() <= u32::MAX as usize
            && block.content.runs.len() <= u32::MAX as usize
            && block.content.runs.iter().all(|run| {
                run.display.start <= u32::MAX as usize
                    && run.display.len() <= u32::MAX as usize
                    && run.source.start <= u32::MAX as usize
                    && run.source.len() <= u32::MAX as usize
            })
    })
}

fn pack_reading_runs(runs: &[Run], compact: bool) -> Vec<u8> {
    let record_size = if compact { 20 } else { 40 };
    let version = if compact { 2 } else { 1 };
    let mut packed = Vec::with_capacity(8 + runs.len() * record_size);
    push_header(&mut packed, version, runs.len());
    for run in runs {
        if compact {
            push_u32(&mut packed, run.display.start as u32);
            push_u32(&mut packed, run.display.len() as u32);
            push_u32(&mut packed, run.source.start as u32);
            push_u32(&mut packed, run.source.len() as u32);
            push_u32(&mut packed, run.mask);
        } else {
            push_usize(&mut packed, run.display.start);
            push_usize(&mut packed, run.display.len());
            push_usize(&mut packed, run.source.start);
            push_usize(&mut packed, run.source.len());
            push_u64(&mut packed, u64::from(run.mask));
        }
    }
    packed
}

fn pack_full_reading_model(model: &Model, revision: u64) -> ReadingModel {
    let block_count = model.blocks.len();
    let run_count = model
        .blocks
        .iter()
        .map(|block| block.content.runs.len())
        .sum::<usize>();
    let text_bytes = model
        .blocks
        .iter()
        .map(|block| block.content.text.len())
        .sum::<usize>();
    let compact = reading_model_is_compact(model);
    let (block_record_size, run_record_size, version) =
        if compact { (36, 20, 2) } else { (64, 40, 1) };
    let mut text = String::with_capacity(text_bytes);
    let mut packed_blocks = Vec::with_capacity(8 + block_count * block_record_size);
    let mut packed_runs = Vec::with_capacity(8 + run_count * run_record_size);
    push_header(&mut packed_blocks, version, block_count);
    push_header(&mut packed_runs, version, run_count);
    let mut display_offset = 0usize;
    let mut run_offset = 0usize;
    for block in &model.blocks {
        let display_length = block.content.display_len();
        if compact {
            push_u64(&mut packed_blocks, block.id);
            push_u32(&mut packed_blocks, block.source.start as u32);
            push_u32(&mut packed_blocks, block.source.len() as u32);
            push_u32(&mut packed_blocks, display_offset as u32);
            push_u32(&mut packed_blocks, display_length as u32);
            push_u32(&mut packed_blocks, run_offset as u32);
            push_u32(&mut packed_blocks, block.content.runs.len() as u32);
            push_u32(
                &mut packed_blocks,
                u32::from(u8::from(block.content.diagram)),
            );
        } else {
            push_u64(&mut packed_blocks, block.id);
            push_usize(&mut packed_blocks, block.source.start);
            push_usize(&mut packed_blocks, block.source.len());
            push_usize(&mut packed_blocks, display_offset);
            push_usize(&mut packed_blocks, display_length);
            push_usize(&mut packed_blocks, run_offset);
            push_usize(&mut packed_blocks, block.content.runs.len());
            push_usize(&mut packed_blocks, u8::from(block.content.diagram) as usize);
        }
        for run in &block.content.runs {
            if compact {
                push_u32(&mut packed_runs, run.display.start as u32);
                push_u32(&mut packed_runs, run.display.len() as u32);
                push_u32(&mut packed_runs, run.source.start as u32);
                push_u32(&mut packed_runs, run.source.len() as u32);
                push_u32(&mut packed_runs, run.mask);
            } else {
                push_usize(&mut packed_runs, run.display.start);
                push_usize(&mut packed_runs, run.display.len());
                push_usize(&mut packed_runs, run.source.start);
                push_usize(&mut packed_runs, run.source.len());
                push_u64(&mut packed_runs, u64::from(run.mask));
            }
        }
        text.push_str(&block.content.text);
        display_offset += display_length;
        run_offset += block.content.runs.len();
    }
    ReadingModel {
        revision,
        rebuilt: model.rebuilt as u64,
        text,
        packed_blocks,
        packed_runs,
        delta_index: FULL_READING_MODEL,
        block_id: 0,
        source_start: 0,
        source_length: 0,
        display_start: 0,
        display_length: 0,
        diagram: false,
    }
}

fn changed_reading_block(old: &Model, new: &Model) -> Option<Option<usize>> {
    if old.blocks.len() != new.blocks.len() {
        return None;
    }
    let changed = old
        .blocks
        .iter()
        .zip(&new.blocks)
        .enumerate()
        .filter_map(|(index, (before, after))| (before.id != after.id).then_some(index))
        .collect::<Vec<_>>();
    if changed.len() <= 1 {
        Some(changed.into_iter().next())
    } else {
        None
    }
}

fn pack_reading_delta(old: &Model, new: &Model, revision: u64) -> Option<ReadingModel> {
    let index = changed_reading_block(old, new)?;
    let Some(index) = index else {
        return Some(ReadingModel {
            revision,
            rebuilt: new.rebuilt as u64,
            text: String::new(),
            packed_blocks: Vec::new(),
            packed_runs: Vec::new(),
            delta_index: EMPTY_READING_DELTA,
            block_id: 0,
            source_start: 0,
            source_length: 0,
            display_start: 0,
            display_length: 0,
            diagram: false,
        });
    };
    let compact = reading_model_is_compact(new);
    if compact != reading_model_is_compact(old) {
        return None;
    }
    let block = &new.blocks[index];
    let display_start = new.blocks[..index]
        .iter()
        .map(|block| block.content.display_len())
        .sum::<usize>();
    Some(ReadingModel {
        revision,
        rebuilt: new.rebuilt as u64,
        text: block.content.text.clone(),
        packed_blocks: Vec::new(),
        packed_runs: pack_reading_runs(&block.content.runs, compact),
        delta_index: index as u64,
        block_id: block.id,
        source_start: block.source.start as u64,
        source_length: block.source.len() as u64,
        display_start: display_start as u64,
        display_length: block.content.display_len() as u64,
        diagram: block.content.diagram,
    })
}
#[derive(Clone, Copy, Debug, uniffi::Enum)]
pub enum SaveChoice {
    Normal,
    KeepMine,
    Recreate,
    ConflictCopy,
}
#[derive(uniffi::Record)]
pub struct DocumentUpdate {
    pub revision: u64,
    pub text: Option<String>,
    pub dirty: bool,
    pub read_only_reason: Option<String>,
    pub issue: DocumentIssue,
    pub message: String,
    pub copy_path: Option<String>,
    pub save_micros: u64,
    pub persistence: DocumentPersistence,
}
#[derive(uniffi::Record)]
pub struct DocumentBlockRange {
    pub ordinal: u32,
    pub start: u64,
    pub length: u64,
}
#[derive(uniffi::Record)]
pub struct DocumentSnapshot {
    pub revision: u64,
    pub text: String,
    pub blocks: Vec<DocumentBlockRange>,
}
#[derive(uniffi::Record)]
pub struct DocumentHeading {
    pub level: u8,
    pub title: String,
    pub start: u64,
}
#[derive(uniffi::Record)]
pub struct DocumentOutline {
    pub revision: u64,
    pub headings: Vec<DocumentHeading>,
}
/// 按小端序连续编码 start:u64、length:u64、语义 mask:u32（每段 20 字节）。
/// 使用 UniFFI 的 bytes 批量传递，避免大型笔记逐字段桥接数十万条记录。
#[derive(uniffi::Record)]
pub struct SourceStyles {
    pub revision: u64,
    pub packed_runs: Vec<u8>,
    pub analysis_micros: u64,
}
#[derive(uniffi::Record)]
pub struct ReadingModel {
    pub revision: u64,
    pub rebuilt: u64,
    pub text: String,
    pub packed_blocks: Vec<u8>,
    pub packed_runs: Vec<u8>,
    /// u64::MAX 表示完整模型；u64::MAX - 1 表示没有变化；其它值表示只替换这一块。
    pub delta_index: u64,
    pub block_id: u64,
    pub source_start: u64,
    pub source_length: u64,
    pub display_start: u64,
    pub display_length: u64,
    pub diagram: bool,
}

fn push_u64(buffer: &mut Vec<u8>, value: u64) {
    buffer.extend_from_slice(&value.to_le_bytes());
}

fn push_u32(buffer: &mut Vec<u8>, value: u32) {
    buffer.extend_from_slice(&value.to_le_bytes());
}

fn push_usize(buffer: &mut Vec<u8>, value: usize) {
    push_u64(buffer, value as u64);
}

fn push_header(buffer: &mut Vec<u8>, version: u32, count: usize) {
    buffer.extend_from_slice(&version.to_le_bytes());
    buffer.extend_from_slice(&(count as u32).to_le_bytes());
}

pub(crate) struct State {
    pub(crate) document: Document,
    pub(crate) root: PathBuf,
    pub(crate) relative: String,
    path: PathBuf,
    standalone: Option<StandaloneDocument>,
    memory: bool,
    baseline: Option<DiskVersion>,
    format: Format,
    permissions: Option<fs::Permissions>,
    recovery: Recovery,
    pending_recovery: Option<(String, Format)>,
    /// 恢复稿里保存的是哪个修订号的完整正文；编辑后修订号变化即自动失效。
    recovery_revision: Option<u64>,
    pending_external: Option<PendingExternal>,
    pub(crate) reading_snapshot: Option<(u64, Model)>,
    pub(crate) media_cache: Option<((u64, u64, u64), Vec<crate::media::MediaBlock>)>,
    pub(crate) image_resolver: hortus_document::media::ImageResolver,
    read_only: Option<String>,
    dirty: bool,
    issue: DocumentIssue,
    message: String,
}
struct StandaloneDocument {
    display_path: PathBuf,
    baseline_path: PathBuf,
    kind: VaultFileKind,
}

struct PendingExternal {
    disk: DiskVersion,
    format: Format,
    text: String,
}
impl State {
    pub(crate) fn is_standalone(&self) -> bool {
        self.standalone.is_some()
    }

    pub(crate) fn file_kind(&self) -> VaultFileKind {
        if let Some(standalone) = &self.standalone {
            return standalone.kind;
        }
        hortus_vault::file_kind(&self.relative).unwrap_or(VaultFileKind::Markdown)
    }

    pub(crate) fn document_kind(&self) -> DocumentKind {
        match self.file_kind() {
            VaultFileKind::Markdown => DocumentKind::Markdown,
            VaultFileKind::Mermaid => DocumentKind::Mermaid,
            VaultFileKind::PlainText => DocumentKind::PlainText,
        }
    }

    /// 只读状态只取决于当前文件（或缺失时的父目录）权限和编码，与正文版本无关。
    fn read_only_reason(path: &Path, disk: Option<&DiskVersion>) -> Option<String> {
        // 只做有效性检查，避免为了权限再解码一次正文。
        let valid = disk.is_none_or(|disk| {
            let bytes = disk
                .bytes
                .strip_prefix(&[0xef, 0xbb, 0xbf][..])
                .unwrap_or(&disk.bytes);
            std::str::from_utf8(bytes).is_ok()
        });
        if !valid {
            return Some("readonly.invalid_utf8".into());
        }
        let writable = if path.exists() {
            note::writable(path)
        } else {
            path.parent().is_some_and(note::writable_directory)
        };
        (!writable).then(|| "readonly.no_write_permission".into())
    }

    fn read_current_disk(&mut self) -> Result<Option<DiskVersion>, CoreError> {
        if let Some(standalone) = &mut self.standalone {
            let target = match note::resolve_standalone_path(&standalone.display_path) {
                Ok(target) => target,
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
                Err(error) => return Err(error.into()),
            };
            let disk = note::read(&target.canonical_path)?;
            let kind_changed = standalone.kind != target.kind;
            standalone.kind = target.kind;
            if self.path != target.canonical_path {
                self.pending_external = None;
                self.permissions = fs::metadata(&target.canonical_path)
                    .ok()
                    .map(|m| m.permissions());
                self.relative = target
                    .canonical_path
                    .file_name()
                    .ok_or_else(|| CoreError::failure("note.invalid_path"))?
                    .to_string_lossy()
                    .into_owned();
                self.root = target.parent_dir;
                self.path = target.canonical_path;
            }
            if kind_changed {
                self.invalidate_derived();
            }
            return Ok(disk);
        }
        note::note_path(&self.root, &self.relative)?;
        if self.file_kind() == VaultFileKind::PlainText
            && let Ok(meta) = fs::symlink_metadata(&self.path)
            && meta.is_file()
            && meta.len() > PLAIN_TEXT_MAX_BYTES
        {
            return Err(CoreError::failure("vault.file_too_large"));
        }
        Ok(note::read(&self.path)?)
    }

    fn baseline_matches_path(&self) -> bool {
        self.standalone
            .as_ref()
            .is_none_or(|document| document.baseline_path == self.path)
    }

    fn can_recreate_standalone(&self) -> bool {
        let Some(standalone) = self.standalone.as_ref() else {
            return false;
        };
        let display = &standalone.display_path;
        let destination = match fs::read_link(display) {
            Ok(target) => match display.parent() {
                Some(parent) => parent.join(target),
                None => return false,
            },
            Err(_) => display.clone(),
        };
        // 对已断链的输入只重建会话原本的目标。
        let same_target = destination
            .parent()
            .and_then(|parent| parent.canonicalize().ok())
            .zip(destination.file_name())
            .is_some_and(|(parent, name)| parent.join(name) == self.path);
        same_target
            && fs::symlink_metadata(&self.path)
                .is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
    }

    fn propose(&mut self, disk: DiskVersion) -> DocumentUpdate {
        let (format, text, _) = Format::decode(&disk.bytes);
        self.read_only = Self::read_only_reason(&self.path, Some(&disk));
        let update = self.update(Some(text.clone()));
        self.pending_external = Some(PendingExternal { disk, format, text });
        update
    }
    fn update(&self, text: Option<String>) -> DocumentUpdate {
        DocumentUpdate {
            revision: self.document.revision(),
            text,
            dirty: self.dirty,
            read_only_reason: self.read_only.clone(),
            issue: self.issue,
            message: self.message.clone(),
            copy_path: None,
            save_micros: 0,
            persistence: self.persistence(),
        }
    }
    /// 最新正文是否已安全持久化。恢复稿存在时它是用户输入的权威副本；
    /// 其余情况只有修订号匹配的恢复稿或干净的笔记文件才算已持久化。
    fn persistence(&self) -> DocumentPersistence {
        if self.pending_recovery.is_some() && !self.dirty {
            return DocumentPersistence::RecoveryDraft;
        }
        if self.recovery_revision == Some(self.document.revision()) {
            return DocumentPersistence::RecoveryDraft;
        }
        if !self.dirty
            && !matches!(
                self.issue,
                DocumentIssue::Conflict | DocumentIssue::Missing | DocumentIssue::SaveFailed
            )
        {
            return DocumentPersistence::Persisted;
        }
        DocumentPersistence::Unsaved
    }
    fn checkpoint(&mut self) -> Result<(), CoreError> {
        if self.memory {
            return Ok(());
        }
        // 待恢复的草稿已经写在恢复文件里；活动文档只是磁盘正文，不能再覆盖它。
        if self.pending_recovery.is_some() {
            return Ok(());
        }
        if self.dirty || matches!(self.issue, DocumentIssue::Conflict | DocumentIssue::Missing) {
            self.recovery
                .write_note(&self.document.text()?, &self.format)?;
            self.recovery_revision = Some(self.document.revision());
        }
        Ok(())
    }
    fn reload(
        &mut self,
        pending: PendingExternal,
        return_text: bool,
    ) -> Result<DocumentUpdate, CoreError> {
        let PendingExternal { disk, format, text } = pending;
        self.format = format;
        self.baseline = Some(disk);
        if let Some(standalone) = &mut self.standalone {
            standalone.baseline_path.clone_from(&self.path);
        }
        self.permissions = fs::metadata(&self.path).ok().map(|m| m.permissions());
        self.read_only = Self::read_only_reason(&self.path, self.baseline.as_ref());
        self.document.reset(&text);
        self.dirty = false;
        self.issue = DocumentIssue::None;
        self.message.clear();
        self.pending_recovery = None;
        self.recovery.clear()?;
        self.recovery_revision = None;
        Ok(self.update(return_text.then_some(text)))
    }
    fn conflict(&mut self, missing: bool) -> Result<DocumentUpdate, CoreError> {
        self.pending_external = None;
        self.issue = if missing {
            DocumentIssue::Missing
        } else {
            DocumentIssue::Conflict
        };
        self.message = if missing {
            "document.missing"
        } else {
            "document.conflict"
        }
        .into();
        self.checkpoint()?;
        Ok(self.update(None))
    }

    /// 重命名后的会话迁移：磁盘路径与恢复稿按新路径重建，正文、未保存状态与
    /// 修订号保持不变；新路径内容与基线一致时刷新指纹并退出 Missing，
    /// 避免随后的 `refresh`/`save` 误报 Missing 或 Conflict。
    fn relocate(&mut self, new_relative: &str) -> Result<(), CoreError> {
        if self.memory {
            return Err(CoreError::failure("document.memory_unsupported"));
        }
        if self.is_standalone() {
            return Err(CoreError::failure("document.standalone_unsupported"));
        }
        let absolute = note::note_path(&self.root, new_relative)?;
        // 平台层先完成磁盘重命名再迁移会话；新路径必须已经存在。
        let meta = fs::symlink_metadata(&absolute).map_err(|error| match error.kind() {
            std::io::ErrorKind::NotFound => CoreError::failure("vault.not_found"),
            _ => CoreError::from(error),
        })?;
        if hortus_vault::is_plain_text(new_relative)
            && meta.is_file()
            && meta.len() > PLAIN_TEXT_MAX_BYTES
        {
            return Err(CoreError::failure("vault.file_too_large"));
        }
        let old_kind = self.document_kind();
        let new_recovery = self.recovery.for_note(new_relative);
        if self.pending_recovery.is_some() || self.recovery_revision.is_some() {
            // 恢复稿 JSON 内含笔记路径归属，须按新路径重写；旧文件随即清理。
            if let Some((text, format)) = self.recovery.load_note()? {
                new_recovery.write_note(&text, &format)?;
            }
            self.recovery.clear()?;
        }
        self.recovery = new_recovery;
        self.relative = new_relative.into();
        self.path = absolute.clone();
        if self.document_kind() != old_kind {
            self.invalidate_derived();
        }
        let disk = note::read(&absolute)?;
        if let Some(disk) = disk.as_ref()
            && note::same_version(self.baseline.as_ref(), Some(disk))
        {
            self.baseline = Some(disk.clone());
            if self.issue == DocumentIssue::Missing {
                self.issue = DocumentIssue::None;
                self.message.clear();
            }
        }
        self.permissions = fs::metadata(&absolute).ok().map(|m| m.permissions());
        self.read_only = Self::read_only_reason(&absolute, disk.as_ref());
        Ok(())
    }
}

struct CheckpointSnapshot {
    text: String,
    format: Format,
    revision: u64,
    recovery: Recovery,
}

struct SaveSnapshot {
    text: String,
    saved_revision: u64,
    format: Format,
    baseline: Option<DiskVersion>,
    permissions: Option<fs::Permissions>,
    path: PathBuf,
    root: PathBuf,
    relative: String,
    standalone: bool,
    conflict_extension: Option<std::ffi::OsString>,
    recovery: Recovery,
    should_checkpoint: bool,
}

impl SaveSnapshot {
    fn write(
        &self,
        path: &Path,
        bytes: &[u8],
        baseline: Option<&DiskVersion>,
        temporary: &Path,
    ) -> Result<DiskVersion, WriteFailure> {
        // Preserve current on-disk permissions and ACL when replacing an existing file;
        // apply cached permissions only when creating a missing file.
        let permissions = if baseline.is_none() {
            self.permissions.clone()
        } else {
            None
        };
        if self.standalone {
            note::atomic_replace_standalone(
                path,
                bytes,
                baseline,
                (!temporary.as_os_str().is_empty()).then_some(temporary),
                permissions,
            )
        } else {
            note::atomic_replace(path, bytes, baseline, temporary, &self.root, permissions)
        }
    }

    fn write_disk(
        &self,
        bytes: &[u8],
        temporary: &Path,
        choice: SaveChoice,
        standalone_disk: Option<&DiskVersion>,
    ) -> Result<SaveDiskOutcome, CoreError> {
        if matches!(choice, SaveChoice::ConflictCopy) {
            let stem = self
                .path
                .file_stem()
                .ok_or_else(|| CoreError::failure("note.invalid_path"))?
                .to_string_lossy();
            let extension = self.path.extension().or(self.conflict_extension.as_deref());
            for index in 1..=10000 {
                let suffix = if index == 1 {
                    String::new()
                } else {
                    format!(" {index}")
                };
                let ext = extension.unwrap_or_default().to_string_lossy();
                let filename = format!("{stem} (conflict copy){suffix}.{ext}");
                let path = self.path.with_file_name(filename);
                match self.write(&path, bytes, None, temporary) {
                    Ok(_) => {
                        let copy_path = if self.standalone {
                            &path
                        } else {
                            path.strip_prefix(&self.root)
                                .map_err(|_| CoreError::failure("note.invalid_path"))?
                        };
                        return Ok(SaveDiskOutcome::ConflictCopy {
                            copy_path: copy_path.to_string_lossy().into_owned(),
                            disk: if self.standalone && standalone_disk.is_none() {
                                None
                            } else {
                                note::read(&self.path)?
                            },
                        });
                    }
                    Err(WriteFailure::Changed) => continue,
                    Err(WriteFailure::Missing) => {
                        return Ok(SaveDiskOutcome::Conflict { missing: true });
                    }
                    Err(WriteFailure::Io(error)) => return Err(error.into()),
                }
            }
            return Err(CoreError::failure("document.conflict_copy_exhausted"));
        }

        let current;
        let baseline = match choice {
            SaveChoice::Normal => self.baseline.as_ref(),
            SaveChoice::KeepMine if self.standalone => standalone_disk,
            SaveChoice::KeepMine => {
                current = note::read(&self.path)?;
                current.as_ref()
            }
            SaveChoice::Recreate => None,
            SaveChoice::ConflictCopy => unreachable!(),
        };
        match self.write(&self.path, bytes, baseline, temporary) {
            Ok(version) => Ok(SaveDiskOutcome::Saved(version)),
            Err(WriteFailure::Changed) => Ok(SaveDiskOutcome::Conflict { missing: false }),
            Err(WriteFailure::Missing) => Ok(SaveDiskOutcome::Conflict { missing: true }),
            Err(WriteFailure::Io(error)) => Err(error.into()),
        }
    }
}

enum SavePrep {
    Early(DocumentUpdate),
    ConflictCheckpoint(Option<CheckpointSnapshot>),
    Write(SaveSnapshot),
}

enum SaveDiskOutcome {
    Saved(DiskVersion),
    ConflictCopy {
        copy_path: String,
        disk: Option<DiskVersion>,
    },
    Conflict {
        missing: bool,
    },
}

#[derive(uniffi::Object)]
pub struct DocumentSession {
    pub(crate) state: Mutex<State>,
    io_lock: Mutex<()>,
    #[cfg(test)]
    save_io_hook: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

#[uniffi::export]
impl WorkspaceCore {
    pub fn open_document(
        &self,
        vault: String,
        path: String,
    ) -> Result<Arc<DocumentSession>, CoreError> {
        let (root, cache) = {
            let store = self.store.lock().unwrap_or_else(|error| error.into_inner());
            let root = fs::canonicalize(vault)?;
            store.validate_vault(&root)?;
            (root, store.directories.cache.clone())
        };
        let absolute = note::note_path(&root, &path)?;
        if hortus_vault::is_plain_text(&path)
            && let Ok(meta) = fs::symlink_metadata(&absolute)
            && meta.is_file()
            && meta.len() > PLAIN_TEXT_MAX_BYTES
        {
            return Err(CoreError::failure("vault.file_too_large"));
        }
        let recovery = Recovery::new(&cache, &root, &path);
        DocumentSession::open(root, path, absolute, recovery, None)
    }

    pub fn open_standalone_document(
        &self,
        path: String,
    ) -> Result<Arc<DocumentSession>, CoreError> {
        let target = note::resolve_standalone_path(Path::new(&path))?;
        let cache = self
            .store
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .directories
            .cache
            .clone();
        let recovery = Recovery::standalone(&cache, &target.display_path);
        let relative = target
            .canonical_path
            .file_name()
            .ok_or_else(|| CoreError::failure("note.invalid_path"))?
            .to_string_lossy()
            .into_owned();
        let standalone = StandaloneDocument {
            display_path: target.display_path,
            baseline_path: target.canonical_path.clone(),
            kind: target.kind,
        };
        DocumentSession::open(
            target.parent_dir,
            relative,
            target.canonical_path,
            recovery,
            Some(standalone),
        )
    }

    pub fn open_memory_document(
        &self,
        vault: Option<String>,
        path: String,
        text: String,
    ) -> Result<Arc<DocumentSession>, CoreError> {
        let (root, cache) = {
            let store = self.store.lock().unwrap_or_else(|error| error.into_inner());
            let root = vault
                .filter(|value| !value.is_empty())
                .and_then(|value| fs::canonicalize(value).ok())
                .filter(|canonical| store.validate_vault(canonical).is_ok())
                .unwrap_or_default();
            (root, store.directories.cache.clone())
        };
        let recovery = Recovery::new(&cache, &root, &path);
        let display_path = if root.as_os_str().is_empty() {
            PathBuf::from(&path)
        } else {
            root.join(&path)
        };
        Ok(DocumentSession::open_memory(
            root,
            path,
            display_path,
            recovery,
            text,
        ))
    }
}

impl DocumentSession {
    fn open_memory(
        root: PathBuf,
        relative: String,
        path: PathBuf,
        recovery: Recovery,
        text: String,
    ) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(State {
                document: Document::new(&text),
                root,
                relative,
                path,
                standalone: None,
                memory: true,
                baseline: None,
                format: Format::default(),
                permissions: None,
                recovery,
                pending_recovery: None,
                recovery_revision: None,
                pending_external: None,
                reading_snapshot: None,
                media_cache: None,
                image_resolver: Default::default(),
                read_only: None,
                dirty: false,
                issue: DocumentIssue::None,
                message: String::new(),
            }),
            io_lock: Mutex::new(()),
            #[cfg(test)]
            save_io_hook: Mutex::new(None),
        })
    }

    fn open(
        root: PathBuf,
        relative: String,
        path: PathBuf,
        recovery: Recovery,
        standalone: Option<StandaloneDocument>,
    ) -> Result<Arc<Self>, CoreError> {
        let recovered = recovery.load_note()?;
        let baseline = note::read(&path)?;
        if baseline.is_none() && recovered.is_none() {
            return Err(CoreError::failure("document.missing"));
        }
        let (format, text, _) = Format::decode(
            baseline
                .as_ref()
                .map(|b| b.bytes.as_slice())
                .unwrap_or_default(),
        );
        let read_only = State::read_only_reason(&path, baseline.as_ref());
        let pending_recovery = recovered.filter(|(saved, _)| saved != &text || baseline.is_none());
        if pending_recovery.is_none() {
            recovery.clear()?;
        }
        let issue = if pending_recovery.is_some() {
            DocumentIssue::Recovery
        } else {
            DocumentIssue::None
        };
        Ok(Arc::new(Self {
            state: Mutex::new(State {
                document: Document::new(&text),
                root,
                relative,
                permissions: fs::metadata(&path).ok().map(|m| m.permissions()),
                path,
                standalone,
                memory: false,
                baseline,
                format,
                recovery,
                pending_recovery,
                recovery_revision: None,
                pending_external: None,
                reading_snapshot: None,
                media_cache: None,
                image_resolver: Default::default(),
                read_only,
                dirty: false,
                issue,
                message: if issue == DocumentIssue::Recovery {
                    "document.recovery".into()
                } else {
                    String::new()
                },
            }),
            io_lock: Mutex::new(()),
            #[cfg(test)]
            save_io_hook: Mutex::new(None),
        }))
    }
}

impl State {
    fn invalidate_derived(&mut self) {
        self.reading_snapshot = None;
        self.media_cache = None;
        self.document.invalidate_derived();
        self.image_resolver = Default::default();
    }
}

impl DocumentSession {
    fn lock_io(&self) -> MutexGuard<'_, ()> {
        self.io_lock.lock().unwrap_or_else(|poisoned| {
            self.io_lock.clear_poison();
            poisoned.into_inner()
        })
    }

    pub(crate) fn lock_state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| {
            let mut state = poisoned.into_inner();
            state.invalidate_derived();
            self.state.clear_poison();
            state
        })
    }

    fn snapshot_checkpoint(state: &State) -> Result<Option<CheckpointSnapshot>, CoreError> {
        if state.memory || state.pending_recovery.is_some() {
            return Ok(None);
        }
        if state.dirty
            || matches!(
                state.issue,
                DocumentIssue::Conflict | DocumentIssue::Missing
            )
        {
            Ok(Some(CheckpointSnapshot {
                text: state.document.text()?,
                format: state.format.clone(),
                revision: state.document.revision(),
                recovery: state.recovery.clone(),
            }))
        } else {
            Ok(None)
        }
    }

    /// 必须在已持 `io_lock` 且未持 `state` 锁时调用：把恢复稿写入移出状态锁。
    fn write_checkpoint_unlocked(&self) -> Result<(), CoreError> {
        let snap = {
            let state = self.lock_state();
            Self::snapshot_checkpoint(&state)?
        };
        if let Some(snap) = snap {
            snap.recovery.write_note(&snap.text, &snap.format)?;
            let mut state = self.lock_state();
            if state.pending_recovery.is_none() {
                state.recovery_revision = Some(snap.revision);
            }
        }
        Ok(())
    }

    /// 保存状态机本体；必须在已持 `io_lock` 且未持 `state` 锁时调用。
    /// 磁盘编码、`atomic_replace`、`fsync` 与恢复稿写入全部在状态锁外执行，
    /// 仅在拍快照与提交基线/状态时短持 `state` 锁。
    fn save_unlocked(&self, temporary: &Path, choice: SaveChoice) -> DocumentUpdate {
        let started = Instant::now();
        let prep_result: Result<SavePrep, CoreError> = (|| {
            let state = self.lock_state();
            if state.memory {
                let mut update = state.update(None);
                update.read_only_reason = Some("readonly.memory".into());
                return Ok(SavePrep::Early(update));
            }
            if state.read_only.is_some() || state.pending_recovery.is_some() {
                return Ok(SavePrep::Early(state.update(None)));
            }
            if matches!(choice, SaveChoice::Normal)
                && matches!(
                    state.issue,
                    DocumentIssue::Conflict | DocumentIssue::Missing
                )
            {
                return Ok(SavePrep::ConflictCheckpoint(Self::snapshot_checkpoint(
                    &state,
                )?));
            }
            if !state.dirty && state.issue != DocumentIssue::Missing {
                return Ok(SavePrep::Early(state.update(None)));
            }
            let text = state.document.text()?;
            let saved_revision = state.document.revision();
            Ok(SavePrep::Write(SaveSnapshot {
                text,
                saved_revision,
                format: state.format.clone(),
                baseline: state.baseline.clone(),
                permissions: state.permissions.clone(),
                path: state.path.clone(),
                root: state.root.clone(),
                relative: state.relative.clone(),
                standalone: state.is_standalone(),
                conflict_extension: state.standalone.as_ref().and_then(|target| {
                    target
                        .display_path
                        .extension()
                        .map(std::ffi::OsStr::to_os_string)
                }),
                recovery: state.recovery.clone(),
                should_checkpoint: state.pending_recovery.is_none()
                    && (state.dirty
                        || matches!(
                            state.issue,
                            DocumentIssue::Conflict | DocumentIssue::Missing
                        )),
            }))
        })();

        let result: Result<DocumentUpdate, CoreError> = (|| {
            let mut snap = match prep_result? {
                SavePrep::Early(update) => return Ok(update),
                SavePrep::ConflictCheckpoint(ckpt) => {
                    if let Some(ckpt) = ckpt {
                        ckpt.recovery.write_note(&ckpt.text, &ckpt.format)?;
                        let mut state = self.lock_state();
                        if state.pending_recovery.is_none() {
                            state.recovery_revision = Some(ckpt.revision);
                        }
                        return Ok(state.update(None));
                    }
                    return Ok(self.lock_state().update(None));
                }
                SavePrep::Write(snap) => snap,
            };

            // 恢复稿只是主文件保存失败时的降级保障；缓存故障不应阻止可写的笔记先落盘。
            let checkpoint_written = snap.should_checkpoint
                && snap.recovery.write_note(&snap.text, &snap.format).is_ok();
            if !snap.standalone {
                note::note_path(&snap.root, &snap.relative)?;
            }
            let bytes = snap.format.encode(&snap.text);

            #[cfg(test)]
            if let Some(hook) = self
                .save_io_hook
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .take()
            {
                hook();
            }

            let disk_outcome = if snap.standalone {
                let (disk, must_resolve) = {
                    let mut state = self.lock_state();
                    let disk = state.read_current_disk()?;
                    let must_resolve = match choice {
                        SaveChoice::Normal => disk.is_none() || !state.baseline_matches_path(),
                        SaveChoice::KeepMine => disk.is_none(),
                        SaveChoice::Recreate => disk.is_none() && !state.can_recreate_standalone(),
                        SaveChoice::ConflictCopy => false,
                    };
                    snap.path.clone_from(&state.path);
                    snap.permissions.clone_from(&state.permissions);
                    (disk, must_resolve)
                };
                if must_resolve {
                    SaveDiskOutcome::Conflict {
                        missing: disk.is_none(),
                    }
                } else {
                    snap.write_disk(&bytes, temporary, choice, disk.as_ref())?
                }
            } else {
                snap.write_disk(&bytes, temporary, choice, None)?
            };

            match disk_outcome {
                SaveDiskOutcome::Saved(version) => {
                    let (update, clear_recovery) = {
                        let mut state = self.lock_state();
                        state.baseline = Some(version);
                        if let Some(standalone) = &mut state.standalone {
                            standalone.baseline_path.clone_from(&snap.path);
                            state.pending_external = None;
                        }
                        state.issue = DocumentIssue::None;
                        state.message.clear();
                        if state.document.revision() == snap.saved_revision {
                            state.dirty = false;
                            state.recovery_revision = None;
                            (state.update(None), true)
                        } else {
                            // 磁盘保存期间已有新编辑：保留 dirty=true，但基线已推进到本次落盘版本。
                            state.dirty = true;
                            if checkpoint_written && state.pending_recovery.is_none() {
                                state.recovery_revision = Some(snap.saved_revision);
                            }
                            (state.update(None), false)
                        }
                    };
                    if clear_recovery {
                        // 主文件已保存，清理恢复稿失败不足以把保存降级为失败。
                        let _ = snap.recovery.clear();
                    }
                    Ok(update)
                }
                SaveDiskOutcome::ConflictCopy { copy_path, disk } => {
                    let (mut update, clear_recovery) = {
                        let mut state = self.lock_state();
                        if let Some(disk) = disk {
                            (state.propose(disk), false)
                        } else {
                            let same_rev = state.document.revision() == snap.saved_revision;
                            state.dirty = !same_rev;
                            state.issue = DocumentIssue::Missing;
                            if same_rev {
                                state.recovery_revision = None;
                            }
                            (state.update(None), same_rev)
                        }
                    };
                    if clear_recovery {
                        snap.recovery.clear()?;
                    }
                    update.copy_path = Some(copy_path);
                    Ok(update)
                }
                SaveDiskOutcome::Conflict { missing } => {
                    let need_ckpt = {
                        let mut state = self.lock_state();
                        state.pending_external = None;
                        state.issue = if missing {
                            DocumentIssue::Missing
                        } else {
                            DocumentIssue::Conflict
                        };
                        state.message = if missing {
                            "document.missing"
                        } else {
                            "document.conflict"
                        }
                        .into();
                        if checkpoint_written
                            && state.document.revision() == snap.saved_revision
                            && state.pending_recovery.is_none()
                        {
                            state.recovery_revision = Some(snap.saved_revision);
                            false
                        } else {
                            true
                        }
                    };
                    if need_ckpt {
                        self.write_checkpoint_unlocked()?;
                    }
                    Ok(self.lock_state().update(None))
                }
            }
        })();

        let mut update = match result {
            Ok(update) => update,
            Err(error) => {
                let _ = error;
                {
                    let mut state = self.lock_state();
                    state.issue = DocumentIssue::SaveFailed;
                    state.message = "document.save_failed".into();
                }
                let _ = self.write_checkpoint_unlocked();
                self.lock_state().update(None)
            }
        };
        update.save_micros = started.elapsed().as_micros() as u64;
        update
    }

    // guard 在 catch_unwind 外，内核异常不会把锁中毒带到下一次保存。
    pub(crate) fn with_core<T>(
        &self,
        work: impl FnOnce(&mut State) -> Result<T, CoreError>,
    ) -> Result<T, CoreError> {
        let mut state = self.lock_state();
        match catch_unwind(AssertUnwindSafe(|| {
            let result = work(&mut state);
            #[cfg(test)]
            if INJECT_CORE_PANIC.replace(false) {
                panic!("inject reading core panic after cache update");
            }
            result
        })) {
            Ok(result) => result,
            Err(_) => {
                state.invalidate_derived();
                Err(CoreError::failure("document.core_panic"))
            }
        }
    }

    fn with_update(&self, work: impl FnOnce(&mut State) -> DocumentUpdate) -> DocumentUpdate {
        let mut state = self.lock_state();
        match catch_unwind(AssertUnwindSafe(|| work(&mut state))) {
            Ok(update) => update,
            Err(_) => {
                state.invalidate_derived();
                state.issue = DocumentIssue::SaveFailed;
                state.message = "document.save_failed".into();
                state.update(None)
            }
        }
    }
}

#[uniffi::export]
impl DocumentSession {
    pub fn file_kind(&self) -> crate::FileKind {
        self.lock_state().file_kind().into()
    }

    pub fn is_standalone(&self) -> bool {
        self.lock_state().is_standalone()
    }

    pub fn canonical_path(&self) -> String {
        self.lock_state().path.to_string_lossy().into_owned()
    }

    pub fn parent_dir(&self) -> String {
        self.lock_state()
            .path
            .parent()
            .unwrap_or_else(|| Path::new(""))
            .to_string_lossy()
            .into_owned()
    }

    pub fn outline(&self) -> Result<DocumentOutline, CoreError> {
        self.with_core(|state| {
            let kind = state.document_kind();
            let headings = state
                .document
                .outline_kind(kind)?
                .iter()
                .map(|heading| DocumentHeading {
                    level: heading.level,
                    title: heading.title.clone(),
                    start: heading.start as u64,
                })
                .collect();
            Ok(DocumentOutline {
                revision: state.document.revision(),
                headings,
            })
        })
    }
    pub fn reading_model(&self) -> Result<ReadingModel, CoreError> {
        self.reading_model_since(u64::MAX)
    }

    pub fn reading_model_since(&self, since: u64) -> Result<ReadingModel, CoreError> {
        self.with_core(|state| {
            let revision = state.document.revision();
            if since != FULL_READING_MODEL
                && since == revision
                && state
                    .reading_snapshot
                    .as_ref()
                    .is_some_and(|(cached_rev, _)| *cached_rev == revision)
            {
                let rebuilt = state.reading_snapshot.as_ref().unwrap().1.rebuilt as u64;
                return Ok(ReadingModel {
                    revision,
                    rebuilt,
                    text: String::new(),
                    packed_blocks: Vec::new(),
                    packed_runs: Vec::new(),
                    delta_index: EMPTY_READING_DELTA,
                    block_id: 0,
                    source_start: 0,
                    source_length: 0,
                    display_start: 0,
                    display_length: 0,
                    diagram: false,
                });
            }
            let kind = state.document_kind();
            let model = state.document.reading_kind(kind)?;
            let previous = state.reading_snapshot.take();
            let result = if since != FULL_READING_MODEL {
                previous
                    .as_ref()
                    .filter(|(previous_revision, _)| *previous_revision == since)
                    .and_then(|(_, previous_model)| {
                        pack_reading_delta(previous_model, &model, revision)
                    })
                    .unwrap_or_else(|| pack_full_reading_model(&model, revision))
            } else {
                pack_full_reading_model(&model, revision)
            };
            state.reading_snapshot = Some((revision, model));
            Ok(result)
        })
    }
    pub fn source_styles(&self, since: u64, force: bool) -> Result<SourceStyles, CoreError> {
        self.with_core(|state| {
            let started = Instant::now();
            let kind = state.document_kind();
            if !force && state.document.is_style_current(kind, since) {
                return Ok(SourceStyles {
                    revision: state.document.revision(),
                    packed_runs: Vec::new(),
                    analysis_micros: started.elapsed().as_micros() as u64,
                });
            }
            let runs = state.document.style_changes_for_kind(kind, since, force)?;
            let analysis_micros = started.elapsed().as_micros() as u64;
            let mut packed_runs = Vec::with_capacity(runs.len() * 20);
            for run in runs {
                packed_runs.extend_from_slice(&(run.range.start as u64).to_le_bytes());
                packed_runs.extend_from_slice(&(run.range.len() as u64).to_le_bytes());
                packed_runs.extend_from_slice(&run.mask.to_le_bytes());
            }
            Ok(SourceStyles {
                revision: state.document.revision(),
                packed_runs,
                analysis_micros,
            })
        })
    }

    pub fn initial(&self) -> Result<DocumentUpdate, CoreError> {
        let state = self.lock_state();
        Ok(state.update(Some(state.document.text()?)))
    }
    pub fn replace(&self, start: u64, length: u64, replacement: String) -> Result<u64, CoreError> {
        let mut state = self.lock_state();
        if state.read_only.is_some() {
            return Err(CoreError::failure("document.read_only"));
        }
        let revision = state
            .document
            .replace(start as usize, length as usize, &replacement)?;
        state.dirty = true;
        Ok(revision)
    }
    pub fn snapshot(&self) -> Result<DocumentSnapshot, CoreError> {
        let state = self.lock_state();
        let text = state.document.text()?;
        let blocks = match state.file_kind() {
            VaultFileKind::Mermaid => vec![DocumentBlockRange {
                ordinal: 1,
                start: 0,
                length: text.encode_utf16().count() as u64,
            }],
            VaultFileKind::PlainText => Vec::new(),
            VaultFileKind::Markdown => Document::mermaid_ranges(&text)
                .into_iter()
                .map(|(ordinal, start, length)| DocumentBlockRange {
                    ordinal,
                    start,
                    length,
                })
                .collect(),
        };
        Ok(DocumentSnapshot {
            revision: state.document.revision(),
            text,
            blocks,
        })
    }
    pub fn failed_save(&self, message: String) -> DocumentUpdate {
        self.with_update(|state| {
            state.issue = DocumentIssue::SaveFailed;
            state.message = if message.starts_with("io.") {
                message
            } else {
                "document.save_failed".into()
            };
            let _ = state.checkpoint();
            state.update(None)
        })
    }
    pub fn checkpoint(&self) -> Result<(), CoreError> {
        let _io = self.lock_io();
        self.write_checkpoint_unlocked()
    }
    pub fn refresh(&self) -> Result<DocumentUpdate, CoreError> {
        let _io = self.lock_io();
        let mut state = self.lock_state();
        if state.memory {
            let mut update = state.update(None);
            update.read_only_reason = Some("readonly.memory".into());
            return Ok(update);
        }
        let disk = state.read_current_disk()?;
        // 权限独立于正文版本，即使字节未变也要重新派生。
        state.read_only = State::read_only_reason(&state.path, disk.as_ref());
        if state.baseline_matches_path()
            && note::same_version(state.baseline.as_ref(), disk.as_ref())
        {
            if state.is_standalone() {
                state.pending_external = None;
            }
            // 回滚把删除的文件按原字节恢复后，干净的标签页必须退出 Missing，
            // 不能停留在“磁盘已删除”的旧状态。
            if disk.is_some()
                && !state.dirty
                && state.pending_recovery.is_none()
                && state.issue == DocumentIssue::Missing
            {
                state.issue = DocumentIssue::None;
                state.message.clear();
            }
            return Ok(state.update(None));
        }
        // 待恢复草稿归用户所有：磁盘变化只更新只读状态，不进入冲突流程，
        // 也不接受外部正文或改写恢复文件。用户恢复后的保存会按旧基线进入 Conflict/Missing。
        if state.pending_recovery.is_some() {
            return Ok(state.update(None));
        }
        if state.dirty {
            return state.conflict(disk.is_none());
        }
        match disk {
            Some(disk) => Ok(state.propose(disk)),
            None => state.conflict(true),
        }
    }

    /// 重命名文件或其父文件夹后的路径迁移：保留内存正文与 `dirty` 状态，
    /// 恢复稿搬到新路径；随后用户 `⌘S` 直接保存到新路径。
    pub fn relocate(&self, new_relative_path: String) -> Result<DocumentUpdate, CoreError> {
        let _io = self.lock_io();
        self.with_core(|state| {
            state.relocate(&new_relative_path)?;
            Ok(state.update(None))
        })
    }
    pub fn use_disk(&self) -> Result<DocumentUpdate, CoreError> {
        let _io = self.lock_io();
        let mut state = self.lock_state();
        if state.memory {
            let mut update = state.update(None);
            update.read_only_reason = Some("readonly.memory".into());
            return Ok(update);
        }
        let disk = state.read_current_disk()?;
        if state.is_standalone() {
            state.read_only = State::read_only_reason(&state.path, disk.as_ref());
        }
        match disk {
            Some(disk) => Ok(state.propose(disk)),
            None => state.conflict(true),
        }
    }
    pub fn accept_external(&self, revision: u64) -> Result<DocumentUpdate, CoreError> {
        let _io = self.lock_io();
        let mut state = self.lock_state();
        if state.memory {
            let mut update = state.update(None);
            update.read_only_reason = Some("readonly.memory".into());
            return Ok(update);
        }
        if state.document.revision() != revision {
            return state.conflict(false);
        }
        match state.pending_external.take() {
            Some(pending) => state.reload(pending, false),
            None => Ok(state.update(None)),
        }
    }
    pub fn recover(&self, restore: bool) -> Result<DocumentUpdate, CoreError> {
        let _io = self.lock_io();
        let mut state = self.lock_state();
        if state.memory {
            let mut update = state.update(None);
            update.read_only_reason = Some("readonly.memory".into());
            return Ok(update);
        }
        if restore {
            if state.read_only.is_some() {
                return Err(CoreError::failure("document.recovery_read_only"));
            }
            if let Some((text, format)) = state.pending_recovery.take() {
                state.format = format;
                state.document.reset(&text);
                // 恢复文件里仍是同一份正文，用户不保存直接关闭也不会丢。
                state.recovery_revision = Some(state.document.revision());
                state.dirty = true;
                state.issue = DocumentIssue::None;
                state.message.clear();
                return Ok(state.update(Some(text)));
            }
        } else {
            state.pending_recovery = None;
            state.recovery.clear()?;
            state.recovery_revision = None;
        }
        state.issue = DocumentIssue::None;
        state.message.clear();
        Ok(state.update(None))
    }
    pub fn save(&self, temporary: String, choice: SaveChoice) -> Result<DocumentUpdate, CoreError> {
        let _io = self.lock_io();
        Ok(self.save_unlocked(Path::new(&temporary), choice))
    }
    /// 关闭、退出前调用：组合输入只写恢复稿，其余情况先写恢复稿再尝试保存笔记。
    /// 返回的 `persistence` 说明最新正文是否至少有一份已落盘。
    pub fn prepare_close(&self, temporary: String, write_note: bool) -> DocumentUpdate {
        let _io = self.lock_io();
        match catch_unwind(AssertUnwindSafe(|| {
            if write_note {
                return self.save_unlocked(Path::new(&temporary), SaveChoice::Normal);
            }
            if self.write_checkpoint_unlocked().is_err() {
                let mut state = self.lock_state();
                state.issue = DocumentIssue::SaveFailed;
                state.message = "document.save_failed".into();
                return state.update(None);
            }
            self.lock_state().update(None)
        })) {
            Ok(update) => update,
            Err(_) => {
                let mut state = self.lock_state();
                state.invalidate_derived();
                state.issue = DocumentIssue::SaveFailed;
                state.message = "document.save_failed".into();
                state.update(None)
            }
        }
    }
    /// 最新正文是否已安全持久化（笔记文件或恢复稿）。
    pub fn persistence(&self) -> DocumentPersistence {
        self.lock_state().persistence()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn poison(session: &DocumentSession) {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            let _guard = session.state.lock().unwrap();
            panic!("inject session poison");
        }));
        assert!(session.state.is_poisoned());
    }

    #[test]
    fn every_session_export_recovers_poison_without_losing_content_or_revision() {
        let f = Fixture::new();
        fs::write(
            f.root.join("n.md"),
            "# Title\n\n> [!note] t\n\n| A |\n|---|\n| $x$ |\n",
        )
        .unwrap();
        let session = f.open("n.md");
        session.replace(0, 0, "edited ".into()).unwrap();
        let snapshot = session.snapshot().unwrap();
        let revision = snapshot.revision;
        let text = snapshot.text;
        session.reading_model().unwrap();
        session.source_styles(u64::MAX, true).unwrap();
        session.outline().unwrap();
        let fresh =
            pack_full_reading_model(&Document::new(&text).reading(false).unwrap(), revision);
        for method in [
            "is_standalone",
            "canonical_path",
            "parent_dir",
            "initial",
            "snapshot",
            "outline",
            "reading_model",
            "reading_model_since",
            "source_styles",
            "math_blocks",
            "media_blocks",
            "attachment_metrics",
            "align_table",
            "replace",
            "checkpoint",
            "refresh",
            "use_disk",
            "accept_external",
            "recover",
            "failed_save",
            "save",
            "prepare_close",
            "persistence",
        ] {
            poison(&session);
            match method {
                "is_standalone" => assert!(!session.is_standalone()),
                "canonical_path" => assert_eq!(
                    PathBuf::from(session.canonical_path()),
                    f.root.join("n.md").canonicalize().unwrap()
                ),
                "parent_dir" => assert_eq!(
                    PathBuf::from(session.parent_dir()),
                    f.root.canonicalize().unwrap()
                ),
                "initial" => {
                    session.initial().unwrap();
                }
                "snapshot" => {
                    session.snapshot().unwrap();
                }
                "outline" => {
                    session.outline().unwrap();
                }
                "reading_model" => {
                    session.reading_model().unwrap();
                }
                "reading_model_since" => {
                    let actual = session.reading_model_since(revision).unwrap();
                    assert_eq!(actual.delta_index, FULL_READING_MODEL);
                    assert_eq!(actual.revision, fresh.revision);
                    assert_eq!(actual.rebuilt, fresh.rebuilt);
                    assert_eq!(actual.text, fresh.text);
                    assert_eq!(actual.packed_blocks, fresh.packed_blocks);
                    assert_eq!(actual.packed_runs, fresh.packed_runs);
                }
                "source_styles" => {
                    assert_eq!(
                        session.source_styles(revision, false).unwrap().packed_runs,
                        session.source_styles(u64::MAX, true).unwrap().packed_runs
                    );
                }
                "math_blocks" => {
                    assert!(session.math_blocks().unwrap().is_empty());
                }
                "media_blocks" => {
                    assert_eq!(session.media_blocks(700., 15.).unwrap().len(), 1);
                }
                "attachment_metrics" => {
                    session.attachment_metrics();
                }
                "align_table" => {
                    session.align_table(0).unwrap();
                }
                "replace" => {
                    assert!(session.replace(u64::MAX, 0, String::new()).is_err());
                }
                "checkpoint" => {
                    session.checkpoint().unwrap();
                }
                "refresh" => {
                    session.refresh().unwrap();
                }
                "use_disk" => {
                    session.use_disk().unwrap();
                    session.lock_state().pending_external = None;
                }
                "accept_external" => {
                    session.accept_external(revision).unwrap();
                }
                "recover" => {
                    session.recover(true).unwrap();
                }
                "failed_save" => {
                    session.failed_save("io.failure".into());
                }
                "save" => {
                    f.save(&session, SaveChoice::Normal);
                }
                "prepare_close" => {
                    session.prepare_close(f.temporary.to_string_lossy().into(), true);
                }
                "persistence" => {
                    session.persistence();
                }
                _ => unreachable!(),
            }
            assert!(!session.state.is_poisoned(), "{method}");
            assert_eq!(session.snapshot().unwrap().text, text, "{method}");
            assert_eq!(session.snapshot().unwrap().revision, revision, "{method}");
        }
        assert_eq!(fs::read_to_string(f.root.join("n.md")).unwrap(), text);
    }

    #[test]
    fn reading_core_panics_return_errors_without_poisoning_session() {
        let f = Fixture::new();
        fs::write(f.root.join("n.md"), "> [!note] t\n\n$x$\n").unwrap();
        let session = f.open("n.md");
        session.lock_state().document.inject_reading_panic();
        assert_eq!(
            session.reading_model_since(0).err().unwrap().to_string(),
            "document.core_panic"
        );
        assert!(!session.state.is_poisoned());
        assert!(session.reading_model().is_ok());
        for method in ["reading", "math", "media", "outline", "styles", "table"] {
            INJECT_CORE_PANIC.set(true);
            let result = match method {
                "reading" => session.reading_model_since(0).map(|_| ()),
                "math" => session.math_blocks().map(|_| ()),
                "media" => session.media_blocks(700., 15.).map(|_| ()),
                "outline" => session.outline().map(|_| ()),
                "styles" => session.source_styles(0, false).map(|_| ()),
                _ => session.align_table(0).map(|_| ()),
            };
            assert_eq!(result.unwrap_err().to_string(), "document.core_panic");
            assert!(!session.state.is_poisoned());
            assert!(session.lock_state().reading_snapshot.is_none());
            assert_eq!(session.snapshot().unwrap().text, "> [!note] t\n\n$x$\n");
            assert!(session.reading_model().is_ok());
        }
    }

    #[test]
    fn recovery_preserves_pending_external_and_recovery_state() {
        let f = Fixture::new();
        fs::write(f.root.join("n.md"), "disk\n").unwrap();
        let session = f.open("n.md");
        fs::write(f.root.join("n.md"), "external\n").unwrap();
        session.refresh().unwrap();
        {
            let mut state = session.lock_state();
            state.pending_recovery = Some(("draft\n".into(), state.format.clone()));
            state.recovery_revision = Some(7);
        }
        poison(&session);
        {
            let state = session.lock_state();
            assert_eq!(state.pending_external.as_ref().unwrap().text, "external\n");
            assert_eq!(state.pending_recovery.as_ref().unwrap().0, "draft\n");
            assert_eq!(state.recovery_revision, Some(7));
            assert!(!state.dirty);
        }
        assert_eq!(
            session.recover(true).unwrap().text.as_deref(),
            Some("draft\n")
        );
    }
    #[test]
    fn callout_comment_edit_can_be_read_saved_and_closed() {
        let f = Fixture::new();
        fs::write(f.root.join("n.md"), "> [!note] t\n").unwrap();
        let session = f.open("n.md");
        session.replace(4, 4, "%%x%%".into()).unwrap();
        let read =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| session.reading_model()));
        let snapshot =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| session.snapshot()));
        let save = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            f.save(&session, SaveChoice::Normal)
        }));
        let close = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            session.prepare_close(f.temporary.to_string_lossy().into(), true)
        }));
        assert!(read.is_ok(), "reading panicked");
        assert!(snapshot.is_ok(), "snapshot panicked after reading");
        assert!(save.is_ok(), "save panicked after reading");
        assert!(close.is_ok(), "close panicked after reading");
        assert_eq!(
            fs::read_to_string(f.root.join("n.md")).unwrap(),
            "> [!%%x%%] t\n"
        );
    }
    use std::os::unix::fs::PermissionsExt;
    struct Fixture {
        _directory: tempfile::TempDir,
        root: PathBuf,
        temporary: PathBuf,
        core: Arc<WorkspaceCore>,
    }
    impl Fixture {
        fn new() -> Self {
            let directory = tempfile::tempdir().unwrap();
            let root = directory.path().join("vault");
            let temporary = directory.path().join("replacement");
            fs::create_dir(&root).unwrap();
            fs::create_dir(&temporary).unwrap();
            let core = WorkspaceCore::in_directories(
                directory.path().join("config").to_string_lossy().into(),
                directory.path().join("cache").to_string_lossy().into(),
            )
            .unwrap();
            Self {
                _directory: directory,
                root,
                temporary,
                core,
            }
        }
        fn open(&self, name: &str) -> Arc<DocumentSession> {
            self.core
                .open_document(self.root.to_string_lossy().into(), name.into())
                .unwrap()
        }
        fn save(&self, session: &DocumentSession, choice: SaveChoice) -> DocumentUpdate {
            session
                .save(self.temporary.to_string_lossy().into(), choice)
                .unwrap()
        }
    }

    #[test]
    fn self_save_external_proposal_race_final_check_and_missing_recreate() {
        let f = Fixture::new();
        let path = f.root.join("note.md");
        fs::write(&path, "原文\n").unwrap();
        let s = f.open("note.md");
        s.replace(0, 0, "本地".into()).unwrap();
        assert_eq!(f.save(&s, SaveChoice::Normal).issue, DocumentIssue::None);
        assert!(s.refresh().unwrap().text.is_none());
        fs::write(&path, "外部\n").unwrap();
        let proposal = s.refresh().unwrap();
        assert!(proposal.text.is_some());
        // 读取外部版本后仍有新键入时，原生层拒绝接受，核心也再次核对修订号。
        s.replace(0, 0, "后来".into()).unwrap();
        assert_eq!(
            s.accept_external(proposal.revision).unwrap().issue,
            DocumentIssue::Conflict
        );
        assert!(s.snapshot().unwrap().text.starts_with("后来"));
        assert_eq!(
            f.save(&s, SaveChoice::Normal).issue,
            DocumentIssue::Conflict
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), "外部\n");
        assert_eq!(f.save(&s, SaveChoice::KeepMine).issue, DocumentIssue::None);
        s.replace(0, 0, "改动".into()).unwrap();
        fs::write(&path, "刚刚改写").unwrap();
        assert_eq!(
            f.save(&s, SaveChoice::Normal).issue,
            DocumentIssue::Conflict
        );
        let disk = s.use_disk().unwrap();
        s.accept_external(disk.revision).unwrap();
        assert_eq!(s.snapshot().unwrap().text, "刚刚改写");
        fs::remove_file(&path).unwrap();
        assert_eq!(s.refresh().unwrap().issue, DocumentIssue::Missing);
        assert_eq!(f.save(&s, SaveChoice::Recreate).issue, DocumentIssue::None);
        assert_eq!(fs::read_to_string(&path).unwrap(), "刚刚改写");
    }

    #[test]
    fn failure_recovery_survives_restart_and_retry_removes_recovery() {
        let f = Fixture::new();
        let path = f.root.join("note.md");
        fs::write(&path, "原文").unwrap();
        let s = f.open("note.md");
        s.replace(0, 0, "未存😀".into()).unwrap();
        for target in [&path, &f.root] {
            fs::set_permissions(
                target,
                fs::Permissions::from_mode(if target == &path { 0o444 } else { 0o555 }),
            )
            .unwrap();
            let update = f.save(&s, SaveChoice::Normal);
            assert_eq!(update.issue, DocumentIssue::SaveFailed);
            assert!(update.dirty);
            assert_eq!(fs::read_to_string(&path).unwrap(), "原文");
            fs::set_permissions(
                target,
                fs::Permissions::from_mode(if target == &path { 0o644 } else { 0o755 }),
            )
            .unwrap();
        }
        let reopened = f.open("note.md");
        assert_eq!(reopened.initial().unwrap().issue, DocumentIssue::Recovery);
        reopened.recover(true).unwrap();
        assert_eq!(reopened.snapshot().unwrap().text, "未存😀原文");
        assert_eq!(
            f.save(&reopened, SaveChoice::Normal).issue,
            DocumentIssue::None
        );
        let again = f.open("note.md");
        assert_eq!(again.initial().unwrap().issue, DocumentIssue::None);
        assert_eq!(again.snapshot().unwrap().text, "未存😀原文");
        assert_eq!(fs::read_dir(&f.root).unwrap().count(), 1);
        assert_eq!(fs::read_dir(&f.temporary).unwrap().count(), 0);
    }

    #[test]
    fn read_only_encoding_permissions_and_recovery_discard() {
        let f = Fixture::new();
        let path = f.root.join("note.md");
        fs::write(&path, [0xff, 0xfe, 65]).unwrap();
        let s = f.open("note.md");
        assert!(s.initial().unwrap().read_only_reason.is_some());
        assert!(s.replace(0, 0, "bad".into()).is_err());
        fs::write(&path, "原文").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o444)).unwrap();
        assert!(
            f.open("note.md")
                .initial()
                .unwrap()
                .read_only_reason
                .is_some()
        );
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        let s = f.open("note.md");
        s.replace(0, 0, "恢复".into()).unwrap();
        s.checkpoint().unwrap();
        let reopened = f.open("note.md");
        assert_eq!(reopened.initial().unwrap().issue, DocumentIssue::Recovery);
        reopened.recover(false).unwrap();
        assert_eq!(
            f.open("note.md").initial().unwrap().issue,
            DocumentIssue::None
        );
    }

    #[test]
    fn refresh_only_proposes_until_the_ui_accepts() {
        let f = Fixture::new();
        let path = f.root.join("note.md");
        fs::write(&path, "原文\n").unwrap();
        let s = f.open("note.md");
        fs::write(&path, "外部\n").unwrap();
        let proposal = s.refresh().unwrap();
        assert_eq!(proposal.text.as_deref(), Some("外部\n"));
        // 提议阶段不能改动核心镜像；接受前原生控件仍可安全提交旧正文上的编辑。
        assert_eq!(s.snapshot().unwrap().text, "原文\n");
        let accepted = s.accept_external(proposal.revision).unwrap();
        assert!(accepted.text.is_none());
        assert_eq!(s.snapshot().unwrap().text, "外部\n");
        assert!(!s.initial().unwrap().dirty);
    }

    #[test]
    fn pending_recovery_survives_external_change_and_delete() {
        let f = Fixture::new();
        let path = f.root.join("note.md");
        fs::write(&path, "磁盘原文\n").unwrap();
        let s = f.open("note.md");
        s.replace(0, 0, "未存草稿".into()).unwrap();
        s.checkpoint().unwrap();
        let reopened = f.open("note.md");
        assert_eq!(reopened.initial().unwrap().issue, DocumentIssue::Recovery);
        assert_eq!(reopened.snapshot().unwrap().text, "磁盘原文\n");

        // 外部修改不改变待恢复状态，也不接受外部正文或改写恢复文件。
        fs::write(&path, "外部版本\n").unwrap();
        let update = reopened.refresh().unwrap();
        assert_eq!(update.issue, DocumentIssue::Recovery);
        assert!(update.text.is_none());
        assert_eq!(reopened.snapshot().unwrap().text, "磁盘原文\n");

        // 用户在外部修改后恢复草稿：基线仍是打开时的旧版本，保存进入冲突而不是覆盖。
        reopened.recover(true).unwrap();
        assert_eq!(reopened.snapshot().unwrap().text, "未存草稿磁盘原文\n");
        assert_eq!(
            f.save(&reopened, SaveChoice::Normal).issue,
            DocumentIssue::Conflict
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), "外部版本\n");

        // 二次重启仍能恢复原草稿。
        let second = f.open("note.md");
        assert_eq!(second.initial().unwrap().issue, DocumentIssue::Recovery);
        second.recover(true).unwrap();
        assert_eq!(second.snapshot().unwrap().text, "未存草稿磁盘原文\n");

        // 磁盘在待恢复期间被删除：先进入 Missing，再按 Recreate 重建。
        let deleted = Fixture::new();
        let deleted_path = deleted.root.join("gone.md");
        fs::write(&deleted_path, "删除前\n").unwrap();
        let draft = deleted.open("gone.md");
        draft.replace(0, 0, "草稿".into()).unwrap();
        draft.checkpoint().unwrap();
        let pending = deleted.open("gone.md");
        fs::remove_file(&deleted_path).unwrap();
        let update = pending.refresh().unwrap();
        assert_eq!(update.issue, DocumentIssue::Recovery);
        assert!(update.text.is_none());
        pending.recover(true).unwrap();
        assert_eq!(
            deleted.save(&pending, SaveChoice::Normal).issue,
            DocumentIssue::Missing
        );
        assert_eq!(
            deleted.save(&pending, SaveChoice::Recreate).issue,
            DocumentIssue::None
        );
        assert_eq!(fs::read_to_string(&deleted_path).unwrap(), "草稿删除前\n");
    }

    #[test]
    fn refresh_rederives_permissions_and_missing_note_recreates() {
        let f = Fixture::new();
        let path = f.root.join("note.md");
        fs::write(&path, "权限\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o444)).unwrap();
        let s = f.open("note.md");
        assert!(s.initial().unwrap().read_only_reason.is_some());
        assert!(s.replace(0, 0, "拒绝".into()).is_err());

        // 正文未变，仅权限变为可写：刷新后立即可编辑。
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        let update = s.refresh().unwrap();
        assert!(update.text.is_none());
        assert_eq!(update.read_only_reason, None);
        s.replace(0, 0, "改".into()).unwrap();
        assert_eq!(f.save(&s, SaveChoice::Normal).issue, DocumentIssue::None);

        // 删除后按父目录权限判断可重建，而不是沿用旧的只读状态。
        fs::remove_file(&path).unwrap();
        let update = s.refresh().unwrap();
        assert_eq!(update.issue, DocumentIssue::Missing);
        assert_eq!(update.read_only_reason, None);
        assert_eq!(f.save(&s, SaveChoice::Recreate).issue, DocumentIssue::None);
        assert_eq!(fs::read_to_string(&path).unwrap(), "改权限\n");
    }

    #[test]
    fn recovery_cache_failure_does_not_block_note_save() {
        let f = Fixture::new();
        let path = f.root.join("note.md");
        fs::write(&path, "原文\n").unwrap();
        let s = f.open("note.md");
        s.replace(0, 0, "草稿".into()).unwrap();
        let recovery = f._directory.path().join("cache").join("recovery");
        fs::create_dir_all(&recovery).unwrap();
        fs::set_permissions(&recovery, fs::Permissions::from_mode(0o555)).unwrap();

        // 恢复缓存不可写不能阻止可写笔记的主文件保存。
        let update = f.save(&s, SaveChoice::Normal);
        assert_eq!(update.issue, DocumentIssue::None);
        assert!(!update.dirty);
        assert_eq!(fs::read_to_string(&path).unwrap(), "草稿原文\n");

        // Conflict 分支仍把恢复稿写入失败作为错误报告。
        fs::write(&path, "外部\n").unwrap();
        s.replace(0, 0, "冲突".into()).unwrap();
        let update = f.save(&s, SaveChoice::Normal);
        assert_eq!(update.issue, DocumentIssue::SaveFailed);
        assert!(update.dirty);
        assert_eq!(fs::read_to_string(&path).unwrap(), "外部\n");
        fs::set_permissions(&recovery, fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn deleted_clean_note_can_recover_after_restart_with_original_encoding() {
        let f = Fixture::new();
        let path = f.root.join("note.md");
        let original = "\u{feff}正文\r\n末尾".as_bytes();
        fs::write(&path, original).unwrap();
        let session = f.open("note.md");
        fs::remove_file(&path).unwrap();
        assert_eq!(session.refresh().unwrap().issue, DocumentIssue::Missing);
        let reopened = f.open("note.md");
        assert_eq!(reopened.initial().unwrap().issue, DocumentIssue::Recovery);
        reopened.recover(true).unwrap();
        assert_eq!(
            f.save(&reopened, SaveChoice::Normal).issue,
            DocumentIssue::None
        );
        assert_eq!(fs::read(path).unwrap(), original);
    }

    #[test]
    fn persistence_tracks_note_saves_and_recovery_drafts() {
        let f = Fixture::new();
        let path = f.root.join("note.md");
        fs::write(&path, "原文\n").unwrap();
        let s = f.open("note.md");
        assert_eq!(s.persistence(), DocumentPersistence::Persisted);

        // 只在内存里的编辑还没有任何落盘副本。
        s.replace(0, 0, "草稿".into()).unwrap();
        assert_eq!(s.persistence(), DocumentPersistence::Unsaved);
        s.checkpoint().unwrap();
        assert_eq!(s.persistence(), DocumentPersistence::RecoveryDraft);

        // 笔记写入成功后恢复稿被清理，状态回到已保存。
        assert_eq!(f.save(&s, SaveChoice::Normal).issue, DocumentIssue::None);
        assert_eq!(s.persistence(), DocumentPersistence::Persisted);
        assert_eq!(fs::read_to_string(&path).unwrap(), "草稿原文\n");

        // 冲突时最新正文由恢复稿承载，关闭标签或退出仍然安全。
        s.replace(0, 0, "冲突".into()).unwrap();
        fs::write(&path, "外部\n").unwrap();
        let update = f.save(&s, SaveChoice::Normal);
        assert_eq!(update.issue, DocumentIssue::Conflict);
        assert_eq!(update.persistence, DocumentPersistence::RecoveryDraft);
        assert_eq!(
            f.open("note.md").persistence(),
            DocumentPersistence::RecoveryDraft
        );
    }

    #[test]
    fn persistence_reports_unsaved_when_note_and_recovery_both_fail() {
        let f = Fixture::new();
        let path = f.root.join("note.md");
        fs::write(&path, "原文\n").unwrap();
        let s = f.open("note.md");
        s.replace(0, 0, "草稿".into()).unwrap();
        let recovery = f._directory.path().join("cache").join("recovery");
        fs::create_dir_all(&recovery).unwrap();
        fs::set_permissions(&recovery, fs::Permissions::from_mode(0o555)).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o444)).unwrap();
        fs::set_permissions(&f.root, fs::Permissions::from_mode(0o555)).unwrap();

        let update = f.save(&s, SaveChoice::Normal);
        assert_eq!(update.issue, DocumentIssue::SaveFailed);
        assert!(update.dirty);
        assert_eq!(update.persistence, DocumentPersistence::Unsaved);
        assert_eq!(s.persistence(), DocumentPersistence::Unsaved);

        // 组合输入期间不写笔记，只把镜像正文写进恢复稿。
        fs::set_permissions(&recovery, fs::Permissions::from_mode(0o755)).unwrap();
        let update = s.prepare_close(String::new(), false);
        assert_eq!(update.persistence, DocumentPersistence::RecoveryDraft);
        assert!(update.text.is_none());

        fs::set_permissions(&f.root, fs::Permissions::from_mode(0o755)).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    }

    #[test]
    fn pending_recovery_is_persisted_until_edited_again() {
        let f = Fixture::new();
        let path = f.root.join("note.md");
        fs::write(&path, "磁盘原文\n").unwrap();
        let s = f.open("note.md");
        s.replace(0, 0, "未存草稿".into()).unwrap();
        s.checkpoint().unwrap();
        let reopened = f.open("note.md");
        assert_eq!(
            reopened.initial().unwrap().persistence,
            DocumentPersistence::RecoveryDraft
        );
        assert_eq!(reopened.persistence(), DocumentPersistence::RecoveryDraft);

        // 恢复稿归用户所有：在它之上继续编辑后，恢复文件不再包含最新正文。
        reopened.replace(0, 0, "新输入".into()).unwrap();
        assert_eq!(reopened.persistence(), DocumentPersistence::Unsaved);
    }

    #[test]
    fn restored_draft_stays_persisted_until_next_edit_or_save() {
        let f = Fixture::new();
        let path = f.root.join("note.md");
        fs::write(&path, "磁盘原文\n").unwrap();
        let s = f.open("note.md");
        s.replace(0, 0, "未存草稿".into()).unwrap();
        s.checkpoint().unwrap();
        let reopened = f.open("note.md");
        reopened.recover(true).unwrap();
        // 恢复文件里仍是同一份正文，尚未保存也不算未持久化。
        assert_eq!(reopened.persistence(), DocumentPersistence::RecoveryDraft);
        assert_eq!(
            f.save(&reopened, SaveChoice::Normal).issue,
            DocumentIssue::None
        );
        assert_eq!(reopened.persistence(), DocumentPersistence::Persisted);
        assert!(!reopened.initial().unwrap().dirty);
    }

    #[test]
    fn relocate_moves_recovery_keeps_dirty_and_never_reports_missing() {
        let f = Fixture::new();
        let cache = f._directory.path().join("cache");
        fs::write(f.root.join("old.md"), "original\n").unwrap();
        let session = f.open("old.md");
        let canonical = f.root.canonicalize().unwrap();
        session.replace(0, 0, "draft ".into()).unwrap();
        session.checkpoint().unwrap();
        let old_recovery = Recovery::new(&cache, &canonical, "old.md");
        assert!(old_recovery.load().unwrap().is_some());
        // 平台层先完成磁盘重命名，再迁移打开的会话。
        fs::rename(f.root.join("old.md"), f.root.join("new.md")).unwrap();
        let update = session.relocate("new.md".into()).unwrap();
        assert!(update.dirty);
        assert_eq!(update.issue, DocumentIssue::None);
        assert_eq!(session.snapshot().unwrap().text, "draft original\n");
        // 恢复稿按新路径重建，旧路径无残留。
        assert!(old_recovery.load().unwrap().is_none());
        assert_eq!(
            Recovery::new(&cache, &canonical, "new.md")
                .load()
                .unwrap()
                .as_deref(),
            Some("draft original\n")
        );
        // 重命名后保存直接落到新路径，刷新也不误报 Missing/Conflict。
        assert_eq!(
            f.save(&session, SaveChoice::Normal).issue,
            DocumentIssue::None
        );
        assert_eq!(
            fs::read_to_string(f.root.join("new.md")).unwrap(),
            "draft original\n"
        );
        let refreshed = session.refresh().unwrap();
        assert_eq!(refreshed.issue, DocumentIssue::None);
        assert!(refreshed.text.is_none());
        assert!(!refreshed.dirty);
        assert_eq!(fs::read_dir(cache.join("recovery")).unwrap().count(), 0);
    }

    #[test]
    fn relocate_recovers_after_restart_and_stays_honest_about_conflicts() {
        let f = Fixture::new();
        fs::write(f.root.join("a.md"), "one\n").unwrap();
        let session = f.open("a.md");
        // 干净会话迁移：内容一致即退出 Missing，不产生冲突提示。
        fs::remove_file(f.root.join("a.md")).unwrap();
        assert_eq!(session.refresh().unwrap().issue, DocumentIssue::Missing);
        fs::write(f.root.join("b.md"), "one\n").unwrap();
        session.relocate("b.md".into()).unwrap();
        let update = session.refresh().unwrap();
        assert_eq!(update.issue, DocumentIssue::None);
        assert!(update.text.is_none());
        // 迁移后外部改动仍如实进入提议/冲突流程，不会被指纹刷新掩盖。
        fs::write(f.root.join("b.md"), "two\n").unwrap();
        let proposal = session.refresh().unwrap();
        assert_eq!(proposal.issue, DocumentIssue::None);
        assert_eq!(proposal.text.as_deref(), Some("two\n"));
        session.accept_external(proposal.revision).unwrap();
        assert_eq!(session.snapshot().unwrap().text, "two\n");
        // 带恢复稿重启：迁移后的草稿按新路径出现。
        let second = Fixture::new();
        fs::write(second.root.join("old.md"), "base\n").unwrap();
        let draft = second.open("old.md");
        draft.replace(0, 0, "unsaved ".into()).unwrap();
        draft.checkpoint().unwrap();
        fs::rename(second.root.join("old.md"), second.root.join("moved.md")).unwrap();
        draft.relocate("moved.md".into()).unwrap();
        let reopened = second.open("moved.md");
        assert_eq!(reopened.initial().unwrap().issue, DocumentIssue::Recovery);
        reopened.recover(true).unwrap();
        assert_eq!(
            second.save(&reopened, SaveChoice::Normal).issue,
            DocumentIssue::None
        );
        assert_eq!(
            fs::read_to_string(second.root.join("moved.md")).unwrap(),
            "unsaved base\n"
        );
    }

    #[test]
    fn relocate_rejects_invalid_and_symlinked_paths() {
        let f = Fixture::new();
        fs::write(f.root.join("a.md"), "one\n").unwrap();
        let session = f.open("a.md");
        for (path, expected) in [
            ("../x.md", "note.invalid_path"),
            ("a/b.md", "vault.not_found"),
        ] {
            let error = session.relocate(path.into()).err().unwrap();
            assert_eq!(error.to_string(), expected, "{path}");
        }
        #[cfg(unix)]
        {
            let outside = tempfile::tempdir().unwrap();
            std::os::unix::fs::symlink(outside.path(), f.root.join("link")).unwrap();
            let error = session.relocate("link/x.md".into()).err().unwrap();
            assert_eq!(error.to_string(), "note.symlink");
        }
        // 拒绝后原会话仍指向旧路径且可继续保存。
        assert_eq!(session.snapshot().unwrap().text, "one\n");
        assert_eq!(
            f.save(&session, SaveChoice::Normal).issue,
            DocumentIssue::None
        );
    }

    #[test]
    fn save_disk_io_does_not_block_concurrent_replace_and_preserves_dirty() {
        use std::sync::Barrier;

        let f = Fixture::new();
        fs::write(f.root.join("concurrent.md"), "base\n").unwrap();
        let session = f.open("concurrent.md");
        let rev1 = session.replace(0, 0, "first ".into()).unwrap();

        let entered_io = Arc::new(Barrier::new(2));
        let release_io = Arc::new(Barrier::new(2));
        {
            let entered = Arc::clone(&entered_io);
            let release = Arc::clone(&release_io);
            *session.save_io_hook.lock().unwrap() = Some(Box::new(move || {
                entered.wait();
                release.wait();
            }));
        }

        let session_bg = Arc::clone(&session);
        let temp_dir = f.temporary.to_string_lossy().into_owned();
        let handle =
            std::thread::spawn(move || session_bg.save(temp_dir, SaveChoice::Normal).unwrap());

        // 等待保存线程释放 state 锁并进入磁盘写入阶段
        entered_io.wait();

        // 此时磁盘 I/O 被屏障阻塞，但 replace 必须立即可执行且推进 revision
        let rev2 = session.replace(0, 0, "second ".into()).unwrap();
        assert!(rev2 > rev1, "concurrent replace must advance revision");

        // 放行磁盘保存完成
        release_io.wait();
        let first_update = handle.join().unwrap();

        // 首次落盘写入的是 rev1；回写 baseline 后必须保留 dirty == true 且不误报冲突
        assert_eq!(first_update.issue, DocumentIssue::None);
        assert!(
            first_update.dirty,
            "newer concurrent edit must keep dirty=true"
        );
        assert_eq!(first_update.revision, rev2);
        assert_eq!(
            fs::read_to_string(f.root.join("concurrent.md")).unwrap(),
            "first base\n"
        );

        // 紧接着保存第二次编辑必须基于推进后的 baseline 直接成功，不能误报冲突
        let second_update = f.save(&session, SaveChoice::Normal);
        assert_eq!(second_update.issue, DocumentIssue::None);
        assert!(!second_update.dirty);
        assert_eq!(second_update.revision, rev2);
        assert_eq!(
            fs::read_to_string(f.root.join("concurrent.md")).unwrap(),
            "second first base\n"
        );
    }

    #[test]
    fn memory_document_supports_full_analysis_and_table_align_without_disk_writes() {
        let f = Fixture::new();
        let image_path = f.root.join("diagram.png");
        fs::write(&image_path, [137u8, 80, 78, 71]).unwrap();
        let cache_dir = f._directory.path().join("cache");
        let source = concat!(
            "# Memory Title\n\n",
            "Inline $x^2$ and ![pic](diagram.png)\n\n",
            "| A | B |\n|---|---|\n| 1 | 22 |\n\n",
            "```mermaid\nflowchart LR\n    A --> B\n```\n",
        );
        let session = f
            .core
            .open_memory_document(
                Some(f.root.to_string_lossy().into_owned()),
                "virtual/window.md".into(),
                source.into(),
            )
            .unwrap();
        assert_eq!(session.initial().unwrap().text.as_deref(), Some(source));
        assert!(
            !session
                .source_styles(u64::MAX, true)
                .unwrap()
                .packed_runs
                .is_empty()
        );
        let outline = session.outline().unwrap();
        assert_eq!(outline.headings.len(), 1);
        assert_eq!(outline.headings[0].title, "Memory Title");

        let media = session.media_blocks(700.0, 15.0).unwrap();
        assert!(media.iter().any(|b| b.image_path.ends_with("diagram.png")));
        assert!(media.iter().any(|b| !b.columns.is_empty() && b.rows > 0));

        let math = session.math_blocks().unwrap();
        assert_eq!(math.len(), 1);
        assert_eq!(math[0].latex, "x^2");

        let diagrams = crate::diagram_blocks(source.into());
        assert_eq!(diagrams.len(), 1);

        let table_offset = source.find("| A |").unwrap() as u64;
        let patch = session.align_table(table_offset).unwrap();
        assert!(patch.is_some());

        // 增量编辑在内存中可用，且所有落盘入口均安全无副作用。
        let updated_rev = session.replace(0, 0, "<!-- top -->\n".into()).unwrap();
        assert!(updated_rev > 0);
        assert!(
            session
                .snapshot()
                .unwrap()
                .text
                .starts_with("<!-- top -->\n")
        );
        session.checkpoint().unwrap();
        let save_update = f.save(&session, SaveChoice::Normal);
        assert_eq!(save_update.issue, DocumentIssue::None);
        assert_eq!(
            save_update.read_only_reason.as_deref(),
            Some("readonly.memory")
        );
        let close_update = session.prepare_close(f.temporary.to_string_lossy().into(), true);
        assert_eq!(close_update.issue, DocumentIssue::None);
        assert_eq!(
            close_update.read_only_reason.as_deref(),
            Some("readonly.memory")
        );
        assert!(session.refresh().unwrap().text.is_none());
        assert!(session.use_disk().unwrap().text.is_none());
        assert!(session.relocate("other.md".into()).is_err());

        // 无 vault（None）同样可纯内存分析。
        let detached = f
            .core
            .open_memory_document(None, "snippet.md".into(), "# Detached\n".into())
            .unwrap();
        assert_eq!(detached.outline().unwrap().headings[0].title, "Detached");
        assert!(detached.media_blocks(700.0, 15.0).unwrap().is_empty());

        // 磁盘库、临时目录与恢复缓存目录均零写入。
        assert_eq!(fs::read_dir(&f.root).unwrap().count(), 1);
        assert_eq!(fs::read_dir(&f.temporary).unwrap().count(), 0);
        assert!(!cache_dir.join("recovery").exists());
    }

    #[test]
    fn folder_save_and_concurrent_refresh_never_trigger_false_conflict() {
        let f = Fixture::new();
        fs::write(f.root.join("doc.md"), "initial\n").unwrap();
        let session = f.open("doc.md");
        session.replace(0, 0, "edited ".into()).unwrap();
        let s_refresh = Arc::clone(&session);
        let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let done_reader = Arc::clone(&done);
        let reader = std::thread::spawn(move || {
            while !done_reader.load(std::sync::atomic::Ordering::Acquire) {
                let update = s_refresh.refresh().unwrap();
                assert_ne!(update.issue, DocumentIssue::Conflict);
            }
        });
        for i in 0..5 {
            session.replace(0, 0, format!("{i}")).unwrap();
            let update = f.save(&session, SaveChoice::Normal);
            assert_eq!(update.issue, DocumentIssue::None);
        }
        done.store(true, std::sync::atomic::Ordering::Release);
        reader.join().unwrap();
    }

    #[test]
    fn session_format_context_and_apply_format_operate_in_place() {
        let f = Fixture::new();
        fs::write(
            f.root.join("fmt.md"),
            "hello **bold** world\n```\ncode\n```\n",
        )
        .unwrap();
        let session = f.open("fmt.md");
        let inside_bold = session.format_context(9, 11).unwrap();
        assert!(inside_bold.bold);
        assert!(!inside_bold.code_block);
        let inside_code = session.format_context(26, 28).unwrap();
        assert!(inside_code.code_block);
        assert!(inside_code.formatting_disabled);
        let edit = session
            .apply_format(0, 5, crate::format::MarkdownFormatAction::Bold)
            .unwrap();
        assert!(edit.changed);
        assert_eq!(edit.replacement, "**hello**");
    }

    #[test]
    fn large_document_format_window_is_bounded_and_offsets_match_full_format() {
        use crate::format::{MarkdownFormatAction, apply_markdown_format, markdown_format_context};
        let f = Fixture::new();
        let unit = |n: usize| {
            format!(
                "# Heading {n:06}\n\nParagraph with target{n:06} word.\n\n```rust\n\ncode line {n:06}\n```\n\n```mermaid\n\nflowchart TD\n    A{n:06} --> B\n```\n\n"
            )
        };
        let base_unit = unit(0);
        let prefixes = [
            (
                "Heading 000000",
                MarkdownFormatAction::Paragraph,
                false,
                false,
            ),
            ("target000000", MarkdownFormatAction::Bold, false, false),
            ("code line 000000", MarkdownFormatAction::Bold, true, false),
            ("flowchart TD", MarkdownFormatAction::Italic, true, true),
        ];
        let unit_len = base_unit.len();
        let relative: Vec<usize> = prefixes
            .iter()
            .map(|(needle, ..)| base_unit.find(needle).unwrap())
            .collect();
        let repetitions = 1_600_000usize.div_ceil(unit_len);
        let text: String = (0..repetitions).map(unit).collect();
        assert!(text.len() >= 1_500_000);
        fs::write(f.root.join("big.md"), &text).unwrap();
        let session = f.open("big.md");
        session.replace(0, 0, String::new()).unwrap();
        let positions = [0usize, repetitions / 2, repetitions - 1];
        for (position_index, &repeat) in positions.iter().enumerate() {
            let base = repeat * unit_len;
            for (index, (needle, action, code_block, diagram)) in prefixes.iter().enumerate() {
                let start = (base + relative[index]) as u64;
                let end = start + needle.len() as u64;
                let context = session.format_context(start, end).unwrap();
                assert_eq!(
                    context,
                    markdown_format_context(text.clone(), start, end),
                    "context mismatch position={position_index} case={index}"
                );
                assert_eq!(context.code_block, *code_block);
                assert_eq!(context.diagram, *diagram);
                assert_eq!(context.formatting_disabled, *code_block);
                if index == 0 {
                    assert_eq!(context.heading_level, 1);
                } else {
                    assert_eq!(context.heading_level, 0);
                }
                if *code_block {
                    assert_eq!(
                        session.apply_format(start, end, *action).unwrap(),
                        crate::format::MarkdownFormatEdit {
                            replace_start: start,
                            replace_length: 0,
                            replacement: String::new(),
                            selection_start: start,
                            selection_end: end,
                            changed: false,
                        }
                    );
                } else {
                    let edit = session.apply_format(start, end, *action).unwrap();
                    assert_eq!(
                        edit,
                        apply_markdown_format(text.clone(), start, end, *action),
                        "edit mismatch position={position_index} case={index}"
                    );
                    assert!(edit.changed);
                    let mut applied = text.clone();
                    applied.replace_range(
                        edit.replace_start as usize
                            ..(edit.replace_start + edit.replace_length) as usize,
                        &edit.replacement,
                    );
                    assert_ne!(applied, text);
                }
                let state = session.lock_state();
                assert!(
                    state.document.last_format_window_units() < 80_000,
                    "window must stay bounded: {}",
                    state.document.last_format_window_units()
                );
                assert!(!state.document.has_cached_text());
            }
        }
        session.source_styles(u64::MAX, true).unwrap();
        let repeat = positions[1];
        let base = repeat * unit_len;
        for (index, &selected) in [0usize, 3].iter().enumerate() {
            let needle = prefixes[selected].0;
            let start = (base + relative[selected]) as u64;
            let end = start + needle.len() as u64;
            let context = session.format_context(start, end).unwrap();
            assert_eq!(
                context,
                markdown_format_context(text.clone(), start, end),
                "styled context mismatch {index}"
            );
            let state = session.lock_state();
            assert!(state.document.last_format_window_units() < 80_000);
        }
    }

    #[test]
    fn rejected_surrogate_split_preserves_snapshot_and_source_styles() {
        let f = Fixture::new();
        fs::write(f.root.join("emoji.md"), "a😀b\n").unwrap();
        let session = f.open("emoji.md");
        let failure = session.replace(2, 0, "x".into()).unwrap_err();
        assert_eq!(failure.to_string(), "document.range_invalid");
        assert_eq!(session.snapshot().unwrap().text, "a😀b\n");
        assert!(
            !session
                .source_styles(u64::MAX, true)
                .unwrap()
                .packed_runs
                .is_empty()
        );
        assert_eq!(session.replace(0, 1, "z".into()).unwrap(), 1);
    }
}
