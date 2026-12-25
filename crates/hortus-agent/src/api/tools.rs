use super::{ApiCancellation, ApiFormat};
use crate::PermissionMode;
use hortus_document::Document;
use hortus_links::{KnowledgeIndex, LinkResolution};
use hortus_search::SearchIndex;
use hortus_vault::{FileKind, PLAIN_TEXT_MAX_BYTES, PLAIN_TEXT_SEARCH_MAX_BYTES, file_kind, note};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};
mod markdown_links;
mod paths;

#[cfg(test)]
pub(super) use paths::XdevFaultGuard;
use paths::{FileStamp, MAX_DIR_DEPTH, NotePath, Paths, Staging};

const MAX_OUTPUT: usize = 64 * 1024;
const MAX_FILES: usize = 20_000;
const MAX_INDEX_BYTES: u64 = 64 * 1024 * 1024;
const STAMP_STABILITY_WINDOW: Duration = Duration::from_secs(2);
const TRUNCATED: &str = "\n[Tool output truncated at 64 KB]";

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum Tool {
    ListFiles,
    ReadNote,
    SearchNotes,
    Backlinks,
    Outline,
    Tags,
    BrokenLinks,
    MermaidCheck,
    CreateNote,
    EditNote,
    WriteNote,
    MoveNote,
    DeleteNote,
}

struct Spec {
    tool: Tool,
    name: &'static str,
    description: &'static str,
    fields: &'static [(&'static str, &'static str, bool)],
}

const PATH: (&str, &str, bool) = ("path", "string", true);
const CONTENT: (&str, &str, bool) = ("content", "string", true);
const SPECS: &[Spec] = &[
    Spec {
        tool: Tool::ListFiles,
        name: "list_files",
        description: "List supported note paths, optionally by directory prefix and file extension.",
        fields: &[("prefix", "string", false), ("suffix", "string", false)],
    },
    Spec {
        tool: Tool::ReadNote,
        name: "read_note",
        description: "Read a note. Optional inclusive 1-based line range returns numbered lines.",
        fields: &[
            PATH,
            ("start_line", "integer", false),
            ("end_line", "integer", false),
        ],
    },
    Spec {
        tool: Tool::SearchNotes,
        name: "search_notes",
        description: "Search note text by keyword and return matching snippets.",
        fields: &[("query", "string", true)],
    },
    Spec {
        tool: Tool::Backlinks,
        name: "backlinks",
        description: "Show inbound and outgoing wiki links for a note.",
        fields: &[PATH],
    },
    Spec {
        tool: Tool::Outline,
        name: "outline",
        description: "Extract Markdown headings with levels and 1-based source lines.",
        fields: &[PATH],
    },
    Spec {
        tool: Tool::Tags,
        name: "tags",
        description: "Summarize vault tags or list notes with a specific tag.",
        fields: &[("tag", "string", false)],
    },
    Spec {
        tool: Tool::BrokenLinks,
        name: "broken_links",
        description: "List missing or ambiguous vault wiki links.",
        fields: &[],
    },
    Spec {
        tool: Tool::MermaidCheck,
        name: "mermaid_check",
        description: "Validate Mermaid syntax. Supply either source or a Markdown/Mermaid note path.",
        fields: &[("source", "string", false), ("path", "string", false)],
    },
    Spec {
        tool: Tool::CreateNote,
        name: "create_note",
        description: "Create a note in an existing directory. Refuses to overwrite.",
        fields: &[PATH, CONTENT],
    },
    Spec {
        tool: Tool::EditNote,
        name: "edit_note",
        description: "Replace an exact nonempty snippet. A unique match is required unless replace_all is true.",
        fields: &[
            PATH,
            ("old_text", "string", true),
            ("new_text", "string", true),
            ("replace_all", "boolean", false),
        ],
    },
    Spec {
        tool: Tool::WriteNote,
        name: "write_note",
        description: "Replace the full contents of an existing note.",
        fields: &[PATH, CONTENT],
    },
    Spec {
        tool: Tool::MoveNote,
        name: "move_note",
        description: "Move a note to a vacant path and update related wiki and Markdown links.",
        fields: &[PATH, ("new_path", "string", true)],
    },
    Spec {
        tool: Tool::DeleteNote,
        name: "delete_note",
        description: "Permanently delete one note file.",
        fields: &[PATH],
    },
];

impl Tool {
    pub(super) fn parse(name: &str) -> Option<Self> {
        SPECS
            .iter()
            .find(|spec| spec.name == name)
            .map(|spec| spec.tool)
    }

    fn spec(self) -> &'static Spec {
        SPECS.iter().find(|spec| spec.tool == self).unwrap()
    }

    pub(super) fn writes(self) -> bool {
        matches!(
            self,
            Self::CreateNote | Self::EditNote | Self::WriteNote | Self::MoveNote | Self::DeleteNote
        )
    }

    fn validate_input(self, input: &Value) -> io::Result<()> {
        let object = input
            .as_object()
            .ok_or_else(|| failure("tool.invalid_arguments"))?;
        for (key, kind, required) in self.spec().fields {
            let valid = match object.get(*key) {
                Some(value) => match *kind {
                    "string" => value.is_string(),
                    "integer" => value.as_u64().is_some_and(|value| value > 0),
                    "boolean" => value.is_boolean(),
                    _ => false,
                },
                None => !required,
            };
            if !valid {
                return Err(failure("tool.invalid_arguments"));
            }
        }
        if object
            .keys()
            .any(|key| !self.spec().fields.iter().any(|field| field.0 == key))
        {
            return Err(failure("tool.invalid_arguments"));
        }
        Ok(())
    }
}

pub(super) fn definitions(format: ApiFormat, mode: PermissionMode) -> Vec<Value> {
    SPECS.iter().filter(|spec| mode != PermissionMode::ReadOnly || !spec.tool.writes()).map(|spec| {
        let properties: serde_json::Map<_, _> = spec.fields.iter()
            .map(|(key, kind, _)| (key.to_string(), json!({ "type": kind }))).collect();
        let required: Vec<_> = spec.fields.iter().filter(|field| field.2).map(|field| field.0).collect();
        let schema = json!({
            "type": "object", "properties": properties, "required": required, "additionalProperties": false
        });
        match format {
            ApiFormat::OpenAi => json!({
                "type": "function", "function": { "name": spec.name, "description": spec.description, "parameters": schema }
            }),
            ApiFormat::Anthropic => json!({
                "name": spec.name, "description": spec.description, "input_schema": schema
            }),
        }
    }).collect()
}

pub(super) fn limit_output(mut text: String) -> String {
    if text.len() > MAX_OUTPUT {
        text.truncate(text.floor_char_boundary(MAX_OUTPUT - TRUNCATED.len()));
        text.push_str(TRUNCATED);
    }
    text
}

struct CachedNote {
    stamp: FileStamp,
    text: Arc<str>,
    valid_utf8: bool,
    bytes_len: u64,
    checked_at: SystemTime,
}

#[derive(Default)]
struct ReadCache {
    notes: BTreeMap<String, CachedNote>,
}

impl ReadCache {
    fn invalidate(&mut self, path: &str) {
        self.notes.remove(path);
    }

    fn invalidate_all(&mut self) {
        self.notes.clear();
    }
}

pub(super) struct VaultTools {
    paths: Paths,
    temporary: Option<PathBuf>,
    cache: Mutex<ReadCache>,
}

impl VaultTools {
    pub(super) fn new(root: PathBuf, temporary: Option<PathBuf>) -> io::Result<Self> {
        Ok(Self {
            paths: Paths::new(root)?,
            temporary,
            cache: Mutex::new(ReadCache::default()),
        })
    }

    pub(super) fn root(&self) -> &Path {
        self.paths.root()
    }

    #[cfg(test)]
    pub(super) fn execute(
        &self,
        tool: Tool,
        input: &Value,
        mode: PermissionMode,
        cancel: &ApiCancellation,
    ) -> io::Result<String> {
        self.execute_with_gate(tool, input, mode, cancel, None)
    }

    pub(super) fn execute_with_gate(
        &self,
        tool: Tool,
        input: &Value,
        mode: PermissionMode,
        cancel: &ApiCancellation,
        allow_write: Option<&dyn Fn() -> bool>,
    ) -> io::Result<String> {
        if tool.writes() && (mode == PermissionMode::ReadOnly || allow_write.is_some_and(|f| !f()))
        {
            return Err(failure("tool.read_only"));
        }
        check_cancel(cancel)?;
        tool.validate_input(input)?;
        #[cfg(test)]
        test_hooks::run(tool, input);
        let path = input["path"].as_str().unwrap_or_default();
        let string = |field: &str| input[field].as_str().unwrap_or_default();
        let output = match tool {
            Tool::ListFiles => {
                let prefix = string("prefix");
                if prefix.starts_with('/') {
                    return Err(failure("tool.invalid_path"));
                }
                let prefix = prefix.trim_end_matches('/');
                if !prefix.is_empty() {
                    paths::validate(prefix)?;
                }
                let base = PathBuf::from(prefix);
                let suffix = string("suffix").to_ascii_lowercase();
                let files: Vec<_> = self
                    .files(base, cancel)?
                    .into_iter()
                    .filter(|file| file.to_ascii_lowercase().ends_with(&suffix))
                    .collect();
                files.join("\n")
            }
            Tool::ReadNote => {
                let version = self.read(path)?;
                let (_, text, _) = note::Format::decode(&version.bytes);
                if input.get("start_line").is_some() || input.get("end_line").is_some() {
                    numbered_lines(
                        &text,
                        input["start_line"].as_u64(),
                        input["end_line"].as_u64(),
                    )?
                } else {
                    text
                }
            }
            Tool::SearchNotes => self.search(string("query"), cancel)?,
            Tool::Backlinks => {
                self.note_path(path, false)?;
                let index = self.knowledge(cancel)?;
                let inbound: Vec<_> = index.backlinks(path).unwrap_or_default().into_iter()
                    .map(|item| json!({"source": item.source, "line": item.line, "context": item.context})).collect();
                let outbound: Vec<_> = index
                    .links(path)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|item| {
                        let mut output = json!({"target": item.target, "line": item.line});
                        if let LinkResolution::Note(path) = item.resolution {
                            output["path"] = json!(path);
                        }
                        output
                    })
                    .collect();
                json!({"backlinks": inbound, "outgoing": outbound}).to_string()
            }
            Tool::Outline => {
                let (_, text, _) = note::Format::decode(&self.read(path)?.bytes);
                outline(
                    &text,
                    file_kind(path).ok_or_else(|| failure("tool.file_type"))?,
                )?
            }
            Tool::Tags => {
                let index = self.knowledge(cancel)?;
                match input["tag"].as_str() {
                    Some(tag) => json!(index.notes_with_tag(tag)).to_string(),
                    None => {
                        let summaries: Vec<_> = index.tags().into_iter()
                            .map(|tag| json!({"tag": tag.tag, "count": tag.count, "notes": tag.notes})).collect();
                        json!(summaries).to_string()
                    }
                }
            }
            Tool::BrokenLinks => {
                let broken: Vec<_> = self.knowledge(cancel)?.broken_links().into_iter()
                    .map(|link| json!({"source": link.source, "target": link.target, "line": link.line, "reason": format!("{:?}", link.reason), "candidates": link.candidates})).collect();
                json!(broken).to_string()
            }
            Tool::MermaidCheck => self.mermaid(input)?,
            Tool::CreateNote => {
                let target = self.note_path_for_write(path, true)?;
                self.save_gated(
                    &target,
                    string("content").as_bytes(),
                    None,
                    cancel,
                    allow_write,
                )?;
                self.cache_guard().invalidate(path);
                json!({"created": path}).to_string()
            }
            Tool::EditNote => self.edit(
                path,
                string("old_text"),
                string("new_text"),
                input["replace_all"].as_bool().unwrap_or(false),
                cancel,
                allow_write,
            )?,
            Tool::WriteNote => {
                let target = self.note_path_for_write(path, false)?;
                let baseline = target.read()?;
                let (format, _, _) = note::Format::decode(&baseline.bytes);
                self.save_gated(
                    &target,
                    &format.encode(string("content")),
                    Some(&baseline),
                    cancel,
                    allow_write,
                )?;
                self.cache_guard().invalidate(path);
                json!({"written": path}).to_string()
            }
            Tool::MoveNote => self.move_note(path, string("new_path"), cancel, allow_write)?,
            Tool::DeleteNote => {
                let target = self.note_path_for_write(path, false)?;
                check_cancel(cancel)?;
                check_write_gate(allow_write)?;
                target.remove()?;
                self.cache_guard().invalidate(path);
                json!({"deleted": path}).to_string()
            }
        };
        Ok(limit_output(output))
    }

    fn cache_guard(&self) -> std::sync::MutexGuard<'_, ReadCache> {
        self.cache.lock().unwrap_or_else(|error| error.into_inner())
    }

    fn note_path(&self, path: &str, missing: bool) -> io::Result<NotePath> {
        let target = self.paths.note(path)?;
        target.check(missing)?;
        Ok(target)
    }

    fn note_path_for_write(&self, path: &str, missing: bool) -> io::Result<NotePath> {
        let target = self.paths.note(path)?;
        target.ensure_writable_path()?;
        target.check(missing)?;
        Ok(target)
    }

    fn files(&self, base: PathBuf, cancel: &ApiCancellation) -> io::Result<Vec<String>> {
        let mut queue = vec![(base, 0usize)];
        let mut files = Vec::new();
        while let Some((directory, depth)) = queue.pop() {
            check_cancel(cancel)?;
            if depth > MAX_DIR_DEPTH {
                return Err(failure("tool.directory_depth_limit"));
            }
            for (name, is_directory) in self.paths.directory_entries(&directory, cancel)? {
                check_cancel(cancel)?;
                let path = directory.join(name);
                if is_directory {
                    if depth == MAX_DIR_DEPTH {
                        return Err(failure("tool.directory_depth_limit"));
                    }
                    queue.push((path, depth + 1));
                } else if let Some(relative) = path.to_str() {
                    if files.len() >= MAX_FILES {
                        return Err(failure("tool.vault_too_large"));
                    }
                    files.push(relative.to_owned());
                }
            }
        }
        files.sort();
        Ok(files)
    }

    fn read(&self, path: &str) -> io::Result<note::DiskVersion> {
        self.paths.note(path)?.read()
    }

    fn read_cached(
        &self,
        path: &str,
        now: SystemTime,
        remaining_budget: &mut u64,
    ) -> io::Result<(Arc<str>, bool, u64)> {
        let note_path = self.paths.note(path)?;
        let stamp = note_path.stamp()?;
        {
            let cache = self.cache_guard();
            if let Some(entry) = cache.notes.get(path)
                && entry.stamp == stamp
                && now
                    .duration_since(entry.checked_at)
                    .is_ok_and(|elapsed| elapsed >= STAMP_STABILITY_WINDOW)
            {
                if entry.bytes_len > *remaining_budget {
                    return Err(failure("tool.vault_too_large"));
                }
                *remaining_budget -= entry.bytes_len;
                return Ok((entry.text.clone(), entry.valid_utf8, entry.bytes_len));
            }
        }
        let version = note_path.read()?;
        let bytes_len = version.bytes.len() as u64;
        if bytes_len > *remaining_budget {
            return Err(failure("tool.vault_too_large"));
        }
        *remaining_budget -= bytes_len;
        let (_, text, valid_utf8) = note::Format::decode(&version.bytes);
        let text: Arc<str> = Arc::from(text);
        self.cache_guard().notes.insert(
            path.to_owned(),
            CachedNote {
                stamp,
                text: text.clone(),
                valid_utf8,
                bytes_len,
                checked_at: now,
            },
        );
        Ok((text, valid_utf8, bytes_len))
    }

    fn knowledge(&self, cancel: &ApiCancellation) -> io::Result<KnowledgeIndex> {
        self.knowledge_gated(cancel, None)
    }

    fn knowledge_gated(
        &self,
        cancel: &ApiCancellation,
        allow_write: Option<&dyn Fn() -> bool>,
    ) -> io::Result<KnowledgeIndex> {
        let files = self.files(PathBuf::new(), cancel)?;
        let now = SystemTime::now();
        let mut remaining = MAX_INDEX_BYTES;
        let mut index = KnowledgeIndex::new();
        let mut live_paths = std::collections::BTreeSet::new();
        for path in files {
            check_cancel(cancel)?;
            if allow_write.is_some_and(|allow| !allow()) {
                return Err(failure("tool.read_only"));
            }
            if hortus_vault::is_knowledge_note(&path) {
                let (text, _, _) = self.read_cached(&path, now, &mut remaining)?;
                live_paths.insert(path.clone());
                index.upsert(path, text.as_ref().to_owned());
            }
        }
        self.cache_guard()
            .notes
            .retain(|path, _| !hortus_vault::is_knowledge_note(path) || live_paths.contains(path));
        Ok(index)
    }

    fn search(&self, query: &str, cancel: &ApiCancellation) -> io::Result<String> {
        if query.trim().is_empty() {
            return Err(failure("tool.invalid_arguments"));
        }
        let files = self.files(PathBuf::new(), cancel)?;
        let now = SystemTime::now();
        let mut remaining = MAX_INDEX_BYTES;
        let mut index = SearchIndex::new();
        let mut live_paths = std::collections::BTreeSet::new();
        for path in files {
            check_cancel(cancel)?;
            let (text, valid, bytes_len) = self.read_cached(&path, now, &mut remaining)?;
            live_paths.insert(path.clone());
            if file_kind(&path) == Some(FileKind::PlainText) {
                if valid && bytes_len <= PLAIN_TEXT_SEARCH_MAX_BYTES {
                    index.upsert_plain_text(path, text.as_ref().to_owned());
                }
            } else {
                index.upsert(path, text.as_ref().to_owned());
            }
        }
        self.cache_guard()
            .notes
            .retain(|path, _| live_paths.contains(path));
        let hits: Vec<_> = index.search_cancelled(query, 5, Some(cancel.flag())).ok_or_else(|| failure("tool.cancelled"))?.into_iter()
            .map(|item| json!({"path": item.path, "count": item.count, "snippets": item.matches.into_iter().map(|item| item.snippet).collect::<Vec<_>>() })).collect();
        check_cancel(cancel)?;
        Ok(json!(hits).to_string())
    }

    fn mermaid(&self, input: &Value) -> io::Result<String> {
        let results: Vec<_> = match (input["path"].as_str(), input["source"].as_str()) {
            (None, Some(source)) => vec![mermaid_result(hortus_diagram::parse_diagram(source), 1)],
            (Some(path), None) => {
                let (_, text, _) = note::Format::decode(&self.read(path)?.bytes);
                match file_kind(path) {
                    Some(FileKind::Mermaid) => {
                        vec![mermaid_result(hortus_diagram::parse_diagram(&text), 1)]
                    }
                    Some(FileKind::Markdown) => hortus_diagram::mermaid_blocks(&text)
                        .into_iter()
                        .map(|block| {
                            mermaid_result(
                                block.parse_diagram(),
                                line_number(&text, block.fence_range.start),
                            )
                        })
                        .collect(),
                    _ => return Err(failure("tool.file_type")),
                }
            }
            _ => return Err(failure("tool.invalid_arguments")),
        };
        Ok(json!({"diagrams": results}).to_string())
    }

    fn staging(&self) -> io::Result<Staging> {
        let base = self.temporary.clone().unwrap_or_else(std::env::temp_dir);
        Staging::new(&base, self.root())
    }

    fn save_gated(
        &self,
        path: &NotePath,
        bytes: &[u8],
        baseline: Option<&note::DiskVersion>,
        cancel: &ApiCancellation,
        allow_write: Option<&dyn Fn() -> bool>,
    ) -> io::Result<note::DiskVersion> {
        check_cancel(cancel)?;
        check_write_gate(allow_write)?;
        path.save(bytes, baseline, &self.staging()?)
    }

    fn edit(
        &self,
        path: &str,
        old: &str,
        new: &str,
        all: bool,
        cancel: &ApiCancellation,
        allow_write: Option<&dyn Fn() -> bool>,
    ) -> io::Result<String> {
        let target = self.note_path_for_write(path, false)?;
        if old.is_empty() {
            return Err(failure("tool.invalid_arguments"));
        }
        let baseline = target.read()?;
        let (format, text, valid) = note::Format::decode(&baseline.bytes);
        if !valid {
            return Err(failure("tool.invalid_utf8"));
        }
        let mut matches = text.match_indices(old);
        let (first, _) = matches.next().ok_or_else(|| failure("tool.no_match"))?;
        let last = if all {
            matches.last().map_or(first, |(index, _)| index)
        } else {
            if matches.next().is_some() {
                return Err(failure("tool.ambiguous_match"));
            }
            first
        };
        let replacement = if all {
            text.replace(old, new)
        } else {
            text.replacen(old, new, 1)
        };
        self.save_gated(
            &target,
            &format.encode(&replacement),
            Some(&baseline),
            cancel,
            allow_write,
        )?;
        self.cache_guard().invalidate(path);
        Ok(json!({"edited": path, "start_line": line_number(&text, first), "end_line": line_number(&text, last + old.len() - 1)}).to_string())
    }

    fn move_note(
        &self,
        path: &str,
        new_path: &str,
        cancel: &ApiCancellation,
        allow_write: Option<&dyn Fn() -> bool>,
    ) -> io::Result<String> {
        let source = self.note_path_for_write(path, false)?;
        let target = self.note_path_for_write(new_path, true)?;
        if target.exists()? {
            return Err(failure("tool.already_exists"));
        }
        let baseline = source.read()?;
        check_size(Path::new(new_path), baseline.bytes.len() as u64)?;
        let (moved_bytes, rewrites) =
            self.plan_move(path, new_path, &baseline, cancel, allow_write)?;
        let temporary = self.staging()?;
        let mut applied: Vec<(Rewrite, note::DiskVersion)> = Vec::new();
        let mut modified_source = None;
        let result = (|| {
            check_cancel(cancel)?;
            check_write_gate(allow_write)?;
            if !baseline.matches(&source.read()?) {
                return Err(failure("tool.changed_on_disk"));
            }
            for rewrite in rewrites {
                check_cancel(cancel)?;
                check_write_gate(allow_write)?;
                let saved =
                    rewrite
                        .path
                        .save(&rewrite.updated, Some(&rewrite.original), &temporary)?;
                applied.push((rewrite, saved));
            }
            if moved_bytes != baseline.bytes {
                check_cancel(cancel)?;
                check_write_gate(allow_write)?;
                modified_source = Some(source.save(&moved_bytes, Some(&baseline), &temporary)?);
            }
            check_cancel(cancel)?;
            check_write_gate(allow_write)?;
            let expected = modified_source.as_ref().unwrap_or(&baseline);
            if !expected.matches(&source.read()?) {
                return Err(failure("tool.changed_on_disk"));
            }
            source.move_to(&target)
        })();
        self.cache_guard().invalidate_all();
        if let Err(error) = result {
            let mut restored = true;
            if let Some(current) = &modified_source {
                restored &= source
                    .save(&baseline.bytes, Some(current), &temporary)
                    .is_ok();
            }
            for (rewrite, saved) in applied.into_iter().rev() {
                restored &= rewrite
                    .path
                    .save(&rewrite.original.bytes, Some(&saved), &temporary)
                    .is_ok();
            }
            return if restored {
                Err(error)
            } else {
                Err(failure("tool.move_rollback_failed"))
            };
        }
        Ok(json!({"from": path, "to": new_path, "notes_updated": applied.len() + usize::from(moved_bytes != baseline.bytes)}).to_string())
    }

    fn plan_move(
        &self,
        path: &str,
        new_path: &str,
        baseline: &note::DiskVersion,
        cancel: &ApiCancellation,
        allow_write: Option<&dyn Fn() -> bool>,
    ) -> io::Result<(Vec<u8>, Vec<Rewrite>)> {
        let index = self.knowledge_gated(cancel, allow_write)?;
        let mut by_note = std::collections::BTreeMap::<String, Vec<Replacement>>::new();
        for edit in index.plan_rename_links(path, new_path) {
            by_note.entry(edit.source).or_default().push(Replacement {
                range: edit.start..edit.end,
                before: edit.before,
                after: edit.after,
            });
        }
        let mut rewrites = Vec::new();
        let mut moved = None;
        for name in self.files(PathBuf::new(), cancel)? {
            check_cancel(cancel)?;
            check_write_gate(allow_write)?;
            let mut edits = by_note.remove(&name).unwrap_or_default();
            if file_kind(&name) != Some(FileKind::Markdown) && edits.is_empty() {
                continue;
            }
            let base = if name == path {
                baseline.clone()
            } else {
                self.read(&name)?
            };
            let (format, text, valid) = note::Format::decode(&base.bytes);
            if let Some(indexed) = index.text(&name)
                && text != indexed
            {
                return Err(failure("tool.changed_on_disk"));
            }
            if file_kind(&name) == Some(FileKind::Markdown) && valid {
                edits.extend(markdown_links::plan(
                    &text,
                    &name,
                    path,
                    new_path,
                    self.root(),
                ));
            }
            if edits.is_empty() {
                continue;
            }
            if !valid {
                return Err(failure("tool.invalid_utf8"));
            }
            let updated = apply_replacements(&base.bytes, format.crlf, edits)?;
            let target = self.note_path(&name, false)?;
            check_size(Path::new(&name), updated.len() as u64)?;
            if name == path {
                moved = Some(updated);
            } else {
                rewrites.push(Rewrite {
                    path: target,
                    original: base,
                    updated,
                });
            }
        }
        Ok((moved.unwrap_or_else(|| baseline.bytes.clone()), rewrites))
    }
}

struct Replacement {
    range: std::ops::Range<usize>,
    before: String,
    after: String,
}

struct Rewrite {
    path: NotePath,
    original: note::DiskVersion,
    updated: Vec<u8>,
}

fn apply_replacements(
    bytes: &[u8],
    file_crlf: bool,
    mut edits: Vec<Replacement>,
) -> io::Result<Vec<u8>> {
    edits.sort_by_key(|edit| edit.range.start);
    let mut output = Vec::with_capacity(bytes.len());
    let bom = usize::from(bytes.starts_with(&[0xef, 0xbb, 0xbf])) * 3;
    output.extend_from_slice(&bytes[..bom]);
    let mut raw = bom;
    let mut normalized = 0;
    for edit in edits {
        if edit.range.start < normalized {
            continue; // A wiki token can be inside a Markdown label.
        }
        while normalized < edit.range.start {
            if bytes
                .get(raw..)
                .is_some_and(|rest| rest.starts_with(b"\r\n"))
            {
                output.write_all(b"\r")?;
                raw += 1;
            }
            output.push(
                *bytes
                    .get(raw)
                    .ok_or_else(|| failure("tool.changed_on_disk"))?,
            );
            raw += 1;
            normalized += 1;
        }
        let (next_raw, saw_crlf) = match_raw_before(bytes, raw, &edit.before)
            .ok_or_else(|| failure("tool.changed_on_disk"))?;
        if saw_crlf || file_crlf {
            let normalized_after = edit.after.replace("\r\n", "\n");
            output.extend_from_slice(normalized_after.replace('\n', "\r\n").as_bytes());
        } else {
            output.extend_from_slice(edit.after.as_bytes());
        }
        normalized = edit.range.end;
        raw = next_raw;
    }
    output.extend_from_slice(&bytes[raw..]);
    Ok(output)
}

fn match_raw_before(bytes: &[u8], start: usize, before: &str) -> Option<(usize, bool)> {
    let mut raw = start;
    let mut saw_crlf = false;
    for &expected in before.as_bytes() {
        if expected == b'\n'
            && bytes
                .get(raw..)
                .is_some_and(|rest| rest.starts_with(b"\r\n"))
        {
            saw_crlf = true;
            raw += 2;
        } else if bytes.get(raw) == Some(&expected) {
            raw += 1;
        } else {
            return None;
        }
    }
    Some((raw, saw_crlf))
}

const MAX_NOTE_BYTES: u64 = 16 * 1024 * 1024;

fn size_limit(path: &Path) -> u64 {
    if file_kind(path) == Some(FileKind::PlainText) {
        PLAIN_TEXT_MAX_BYTES
    } else {
        MAX_NOTE_BYTES
    }
}

fn check_size(path: &Path, size: u64) -> io::Result<()> {
    if size > size_limit(path) {
        Err(failure("tool.file_too_large"))
    } else {
        Ok(())
    }
}

fn numbered_lines(text: &str, start: Option<u64>, end: Option<u64>) -> io::Result<String> {
    let start = start.unwrap_or(1);
    let end = end.unwrap_or(u64::MAX);
    if start > end {
        return Err(failure("tool.invalid_line_range"));
    }
    let mut output = String::new();
    for (index, text) in text.split('\n').enumerate() {
        let line = index as u64 + 1;
        if line > end {
            break;
        }
        if line >= start {
            use std::fmt::Write;
            let _ = writeln!(output, "{line}: {text}");
            if output.len() > MAX_OUTPUT {
                break;
            }
        }
    }
    Ok(output)
}

fn outline(text: &str, kind: FileKind) -> io::Result<String> {
    if kind != FileKind::Markdown {
        return Err(failure("tool.file_type"));
    }
    let mut document = Document::new(text);
    let headings = document.outline(false)?;
    let mut line_starts = vec![0];
    let mut utf16 = 0;
    for ch in text.chars() {
        utf16 += ch.len_utf16();
        if ch == '\n' {
            line_starts.push(utf16);
        }
    }
    let outline: Vec<_> = headings.iter().map(|item| {
        json!({"line": line_starts.partition_point(|&start| start <= item.start), "level": item.level, "title": item.title})
    }).collect();
    Ok(json!(outline).to_string())
}

fn mermaid_result(
    result: Result<hortus_diagram::Diagram, hortus_diagram::DiagramError>,
    line: usize,
) -> Value {
    match result {
        Ok(_) => json!({"line": line, "valid": true}),
        Err(error) => json!({"line": line, "valid": false, "error": error.to_string()}),
    }
}

fn line_number(text: &str, offset: usize) -> usize {
    text.as_bytes()[..offset]
        .iter()
        .filter(|&&byte| byte == b'\n')
        .count()
        + 1
}

fn failure(key: &'static str) -> io::Error {
    io::Error::other(key)
}

fn check_cancel(cancel: &ApiCancellation) -> io::Result<()> {
    if cancel.is_cancelled() {
        Err(failure("tool.cancelled"))
    } else {
        Ok(())
    }
}

fn check_write_gate(allow_write: Option<&dyn Fn() -> bool>) -> io::Result<()> {
    if allow_write.is_some_and(|allow| !allow()) {
        Err(failure("tool.read_only"))
    } else {
        Ok(())
    }
}

pub(super) fn error_text(error: io::Error) -> String {
    let text = error.to_string();
    if text.starts_with("tool.") || text.starts_with("note.") {
        return text;
    }
    match error.kind() {
        io::ErrorKind::NotFound => "tool.not_found",
        io::ErrorKind::AlreadyExists => "tool.already_exists",
        io::ErrorKind::PermissionDenied => "tool.permission_denied",
        _ => "tool.io_error",
    }
    .into()
}

#[cfg(test)]
pub(super) mod test_hooks {
    use super::Tool;
    use serde_json::Value;
    use std::sync::{Arc, Mutex};

    pub(in crate::api) type Hook = Arc<dyn Fn(Tool, &Value) + Send + Sync>;

    static TOOL_HOOK: Mutex<Option<Hook>> = Mutex::new(None);

    pub(in crate::api) fn install(hook: Option<Hook>) {
        *TOOL_HOOK.lock().unwrap_or_else(|error| error.into_inner()) = hook;
    }

    pub(super) fn run(tool: Tool, input: &Value) {
        let hook = TOOL_HOOK
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone();
        if let Some(hook) = hook {
            hook(tool, input);
        }
    }
}
