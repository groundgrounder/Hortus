//! Unified source-link resolution, 10-format boundary classification,
//! executable-file security guardrails, and external editor UniFFI exports.

use crate::{
    CoreError, EditableConfigFullInfo, EditableConfigInputInfo, StructuredAgentProfileInfo,
    VaultHandle, WorkspaceCore, convert_structured_profile, editable_config_full_info,
};
use hortus_links::{
    LinkResolution, MarkdownLinkKind, SourceAnchor, SourceLinkKind,
    extract_markdown_link_at_utf16 as links_extract_markdown_link,
    parse_source_link as links_parse_source_link,
    parse_wiki_target_and_anchor as links_parse_wiki_target_and_anchor,
};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Component, Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct MarkdownLinkHitInfo {
    pub destination: String,
    pub title: Option<String>,
    /// `"inline"` | `"reference"` | `"autolink"`
    pub kind: String,
    pub start_utf16: u64,
    pub end_utf16: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct WikiLinkHitInfo {
    pub target: String,
    pub heading: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct SourceLinkResolutionInfo {
    /// `"external_url"` | `"same_document"` | `"vault_note"` | `"standalone_file"` |
    /// `"external_file"` | `"blocked_executable"` | `"unsafe_scheme"` | `"not_found"` |
    /// `"not_a_file"` | `"ambiguous"` | `"invalid"`
    pub kind: String,
    pub resolved_path: Option<String>,
    pub vault_relative_path: Option<String>,
    pub heading: Option<String>,
    pub start_line: Option<u32>,
    pub end_line: Option<u32>,
    pub column: Option<u32>,
    pub reason: Option<String>,
    pub candidates: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ExternalEditorPresetInfo {
    pub id: String,
    pub display_name: String,
    pub command: String,
    pub args: Vec<String>,
    pub args_without_line: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ExternalEditorConfigInfo {
    pub preset: Option<String>,
    pub command: Option<String>,
    pub args: Vec<String>,
    pub configured: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ExternalEditorProbeInfo {
    pub configured: bool,
    pub available: bool,
    pub executable: Option<String>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ExternalEditorLaunchInfo {
    pub executable: String,
    pub args: Vec<String>,
}

#[uniffi::export]
pub fn extract_markdown_link_at_utf16(
    text: String,
    utf16_offset: u64,
) -> Option<MarkdownLinkHitInfo> {
    let offset = usize::try_from(utf16_offset).ok()?;
    let hit = links_extract_markdown_link(&text, offset)?;
    Some(MarkdownLinkHitInfo {
        destination: hit.destination,
        title: hit.title,
        kind: match hit.kind {
            MarkdownLinkKind::Inline => "inline",
            MarkdownLinkKind::Reference => "reference",
            MarkdownLinkKind::Autolink => "autolink",
        }
        .into(),
        start_utf16: hit.start_utf16 as u64,
        end_utf16: hit.end_utf16 as u64,
    })
}

#[uniffi::export]
pub fn extract_wiki_link_at_utf16(text: String, utf16_offset: u64) -> Option<WikiLinkHitInfo> {
    let offset = usize::try_from(utf16_offset).ok()?;
    let link = hortus_links::extract_wiki_link_at_utf16(&text, offset)?;
    Some(WikiLinkHitInfo {
        target: link.raw_target,
        heading: link.heading,
    })
}

#[uniffi::export]
pub fn external_editor_presets() -> Vec<ExternalEditorPresetInfo> {
    hortus_config::EXTERNAL_EDITOR_PRESETS
        .iter()
        .map(|preset| ExternalEditorPresetInfo {
            id: preset.id.into(),
            display_name: preset.display_name.into(),
            command: preset.command.into(),
            args: preset.args.iter().map(|s| (*s).into()).collect(),
            args_without_line: preset
                .args_without_line
                .iter()
                .map(|s| (*s).into())
                .collect(),
        })
        .collect()
}

#[uniffi::export]
pub fn resolve_source_link(
    raw_link: String,
    source_file_path: String,
    vault_root: Option<String>,
    external_editor_configured: bool,
) -> SourceLinkResolutionInfo {
    let parsed = links_parse_source_link(&raw_link);
    match parsed.kind {
        SourceLinkKind::ExternalUrl => SourceLinkResolutionInfo {
            kind: "external_url".into(),
            resolved_path: Some(parsed.target),
            vault_relative_path: None,
            heading: None,
            start_line: None,
            end_line: None,
            column: None,
            reason: None,
            candidates: Vec::new(),
        },
        SourceLinkKind::UnsafeScheme => SourceLinkResolutionInfo {
            kind: "unsafe_scheme".into(),
            resolved_path: None,
            vault_relative_path: None,
            heading: None,
            start_line: None,
            end_line: None,
            column: None,
            reason: Some(parsed.target),
            candidates: Vec::new(),
        },
        SourceLinkKind::SameDocument => SourceLinkResolutionInfo {
            kind: "same_document".into(),
            resolved_path: (!source_file_path.trim().is_empty()).then_some(source_file_path),
            vault_relative_path: None,
            heading: parsed.anchor.heading,
            start_line: parsed.anchor.start_line,
            end_line: parsed.anchor.end_line,
            column: parsed.anchor.column,
            reason: None,
            candidates: Vec::new(),
        },
        SourceLinkKind::Invalid => invalid_resolution(),
        SourceLinkKind::LocalPath => {
            let Some(candidate) =
                resolve_local_candidate(&parsed.target, &source_file_path, vault_root.as_deref())
            else {
                return invalid_resolution();
            };
            classify_local_target(
                &candidate,
                vault_root.as_deref(),
                parsed.anchor,
                external_editor_configured,
            )
        }
    }
}

#[uniffi::export]
impl VaultHandle {
    /// Resolves a wiki link (including `#L42` / `#L42-L60` / `:42` line anchors
    /// and companion plain-text files inside the vault such as `[[config.toml#L12]]`).
    pub fn resolve_wiki_source_link(
        &self,
        source_path: String,
        raw_target: String,
        raw_heading: Option<String>,
        external_editor_configured: bool,
    ) -> SourceLinkResolutionInfo {
        let (clean_target, anchor) =
            links_parse_wiki_target_and_anchor(&raw_target, raw_heading.as_deref());
        let root_str = self.vault.root().to_string_lossy().into_owned();
        if clean_target.is_empty() {
            if anchor.is_empty() {
                return invalid_resolution();
            }
            let source_abs = self.vault.root().join(&source_path);
            return SourceLinkResolutionInfo {
                kind: "same_document".into(),
                resolved_path: Some(source_abs.to_string_lossy().into_owned()),
                vault_relative_path: Some(source_path),
                heading: anchor.heading,
                start_line: anchor.start_line,
                end_line: anchor.end_line,
                column: anchor.column,
                reason: None,
                candidates: Vec::new(),
            };
        }

        let resolution = {
            let links = self
                .links
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            links.resolve(&source_path, &clean_target)
        };
        match resolution {
            LinkResolution::Note(rel_path) => {
                let abs = self.vault.root().join(&rel_path);
                classify_local_target(&abs, Some(&root_str), anchor, external_editor_configured)
            }
            LinkResolution::Ambiguous(candidates) => SourceLinkResolutionInfo {
                kind: "ambiguous".into(),
                resolved_path: None,
                vault_relative_path: None,
                heading: anchor.heading,
                start_line: anchor.start_line,
                end_line: anchor.end_line,
                column: anchor.column,
                reason: None,
                candidates,
            },
            LinkResolution::Attachment | LinkResolution::Broken => {
                let source_abs = self.vault.root().join(&source_path);
                if let Some(candidate) = resolve_local_candidate(
                    &clean_target,
                    &source_abs.to_string_lossy(),
                    Some(&root_str),
                ) && candidate.exists()
                {
                    return classify_local_target(
                        &candidate,
                        Some(&root_str),
                        anchor,
                        external_editor_configured,
                    );
                }

                // Bare companion filename inside the vault (e.g. `[[config.toml#L12]]`).
                if !clean_target.contains('/') && !clean_target.contains('\\') {
                    let matches = find_vault_companion_files(self.vault.root(), &clean_target);
                    if matches.len() == 1 {
                        let candidate = self.vault.root().join(&matches[0]);
                        return classify_local_target(
                            &candidate,
                            Some(&root_str),
                            anchor,
                            external_editor_configured,
                        );
                    }
                    if matches.len() > 1 {
                        return SourceLinkResolutionInfo {
                            kind: "ambiguous".into(),
                            resolved_path: None,
                            vault_relative_path: None,
                            heading: anchor.heading,
                            start_line: anchor.start_line,
                            end_line: anchor.end_line,
                            column: anchor.column,
                            reason: None,
                            candidates: matches,
                        };
                    }
                }

                SourceLinkResolutionInfo {
                    kind: "not_found".into(),
                    resolved_path: None,
                    vault_relative_path: None,
                    heading: anchor.heading,
                    start_line: anchor.start_line,
                    end_line: anchor.end_line,
                    column: anchor.column,
                    reason: Some(clean_target),
                    candidates: Vec::new(),
                }
            }
        }
    }
}

#[uniffi::export]
impl WorkspaceCore {
    pub fn external_editor_config(&self) -> Result<ExternalEditorConfigInfo, CoreError> {
        let config = self
            .store
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .external_editor()?;
        Ok(external_editor_config_info(config))
    }

    pub fn save_editable_config_with_editor(
        &self,
        input: EditableConfigInputInfo,
        agent_profiles: Vec<StructuredAgentProfileInfo>,
        agent_default_profile: Option<String>,
        external_editor: ExternalEditorConfigInfo,
        expected_digest: Option<String>,
    ) -> Result<EditableConfigFullInfo, CoreError> {
        let default_view = match input.default_view.as_str() {
            "reading" => hortus_config::ViewMode::Reading,
            "editing" => hortus_config::ViewMode::Editing,
            _ => return Err(CoreError::failure("config.default_view_invalid")),
        };
        let profiles = agent_profiles
            .into_iter()
            .map(convert_structured_profile)
            .collect::<Result<Vec<_>, _>>()?;
        let editor = convert_external_editor_config(external_editor);
        let saved = self
            .store
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .save_config_with_profiles_and_editor(
                &hortus_config::EditableConfigInput {
                    settings: hortus_config::Settings {
                        font_size: input.font_size,
                        default_view,
                        body_font: input.body_font,
                        code_font: input.code_font,
                        terminal_font: input.terminal_font,
                    },
                    agent_command: input.agent_command,
                    agent_args: input.agent_args,
                },
                &profiles,
                agent_default_profile.as_deref(),
                &editor,
                expected_digest.as_deref(),
            )?;
        Ok(editable_config_full_info(saved))
    }

    pub fn probe_external_editor(
        &self,
        config: ExternalEditorConfigInfo,
        login_path: Option<String>,
    ) -> ExternalEditorProbeInfo {
        let editor = convert_external_editor_config(config);
        let status = hortus_config::probe_external_editor(
            &editor,
            login_path.as_deref().map(std::ffi::OsStr::new),
        );
        ExternalEditorProbeInfo {
            configured: status.configured,
            available: status.available,
            executable: status.executable,
            error: status.error,
        }
    }

    pub fn prepare_external_editor_launch(
        &self,
        file_path: String,
        start_line: Option<u32>,
        end_line: Option<u32>,
        column: Option<u32>,
        login_path: Option<String>,
    ) -> Result<ExternalEditorLaunchInfo, CoreError> {
        let editor = self
            .store
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .external_editor()?;
        let launch = hortus_config::prepare_external_editor_launch(
            &editor,
            &file_path,
            start_line,
            end_line,
            column,
            login_path.as_deref().map(std::ffi::OsStr::new),
        )?;
        Ok(ExternalEditorLaunchInfo {
            executable: launch.executable,
            args: launch.args,
        })
    }
}

fn external_editor_config_info(
    config: hortus_config::ExternalEditorConfig,
) -> ExternalEditorConfigInfo {
    let configured = config.is_configured();
    ExternalEditorConfigInfo {
        preset: config.preset,
        command: config.command,
        args: config.args,
        configured,
    }
}

pub(crate) fn convert_external_editor_config(
    info: ExternalEditorConfigInfo,
) -> hortus_config::ExternalEditorConfig {
    hortus_config::ExternalEditorConfig {
        preset: info.preset,
        command: info.command,
        args: info.args,
    }
}

fn invalid_resolution() -> SourceLinkResolutionInfo {
    SourceLinkResolutionInfo {
        kind: "invalid".into(),
        resolved_path: None,
        vault_relative_path: None,
        heading: None,
        start_line: None,
        end_line: None,
        column: None,
        reason: None,
        candidates: Vec::new(),
    }
}

fn resolve_local_candidate(
    raw_target: &str,
    source_file_path: &str,
    vault_root: Option<&str>,
) -> Option<PathBuf> {
    let target = raw_target.trim();
    if target.is_empty() || target.contains('\0') {
        return None;
    }

    // Home-relative path `~/...`
    if target == "~" || target.starts_with("~/") {
        let home = std::env::home_dir()?;
        let joined = if target == "~" {
            home
        } else {
            home.join(&target[2..])
        };
        return Some(lexical_normalize(&joined));
    }

    let path = Path::new(target);
    if path.is_absolute() {
        return Some(lexical_normalize(path));
    }

    let source_dir = (!source_file_path.trim().is_empty())
        .then(|| Path::new(source_file_path).parent())
        .flatten()
        .filter(|dir| !dir.as_os_str().is_empty());

    let primary = if let Some(dir) = source_dir {
        Some(lexical_normalize(&dir.join(path)))
    } else {
        vault_root
            .filter(|root| !root.trim().is_empty())
            .map(|root| lexical_normalize(&Path::new(root).join(path)))
    };

    if let Some(ref candidate) = primary
        && candidate.exists()
    {
        return primary;
    }

    // Fallback to vault root for non-explicit relative paths (e.g. `src/main.rs` from a nested note or Agent reply).
    if let Some(root) = vault_root.filter(|root| !root.trim().is_empty())
        && !target.starts_with("./")
        && !target.starts_with("../")
    {
        let from_root = lexical_normalize(&Path::new(root).join(path));
        if from_root.exists() {
            return Some(from_root);
        }
    }

    primary
}

fn lexical_normalize(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => normalized.push(prefix.as_os_str()),
            Component::RootDir => normalized.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if !normalized.pop() {
                    normalized.push(component.as_os_str());
                }
            }
            Component::Normal(part) => normalized.push(part),
        }
    }
    normalized
}

fn classify_local_target(
    candidate: &Path,
    vault_root: Option<&str>,
    anchor: SourceAnchor,
    external_editor_configured: bool,
) -> SourceLinkResolutionInfo {
    let candidate_str = candidate.to_string_lossy().into_owned();
    let metadata = match fs::metadata(candidate) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return SourceLinkResolutionInfo {
                kind: "not_found".into(),
                resolved_path: Some(candidate_str),
                vault_relative_path: None,
                heading: anchor.heading,
                start_line: anchor.start_line,
                end_line: anchor.end_line,
                column: anchor.column,
                reason: None,
                candidates: Vec::new(),
            };
        }
        Err(_) => {
            return SourceLinkResolutionInfo {
                kind: "not_found".into(),
                resolved_path: Some(candidate_str),
                vault_relative_path: None,
                heading: anchor.heading,
                start_line: anchor.start_line,
                end_line: anchor.end_line,
                column: anchor.column,
                reason: None,
                candidates: Vec::new(),
            };
        }
    };

    let canonical = fs::canonicalize(candidate).unwrap_or_else(|_| candidate.to_path_buf());
    let canonical_str = canonical.to_string_lossy().into_owned();

    // Check package names and executable headers before using the text extension.
    if is_bundle_or_binary_extension(candidate)
        || is_bundle_or_binary_extension(&canonical)
        || (metadata.is_file() && has_binary_executable_magic(&canonical, &metadata))
    {
        return SourceLinkResolutionInfo {
            kind: "blocked_executable".into(),
            resolved_path: Some(canonical_str),
            vault_relative_path: None,
            heading: anchor.heading,
            start_line: anchor.start_line,
            end_line: anchor.end_line,
            column: anchor.column,
            reason: Some("binary_or_bundle".into()),
            candidates: Vec::new(),
        };
    }

    if !metadata.is_file() {
        return SourceLinkResolutionInfo {
            kind: "not_a_file".into(),
            resolved_path: Some(canonical_str),
            vault_relative_path: None,
            heading: anchor.heading,
            start_line: anchor.start_line,
            end_line: anchor.end_line,
            column: anchor.column,
            reason: None,
            candidates: Vec::new(),
        };
    }

    // Plan B 10-format boundary (13 extensions, single source of truth from `hortus-vault`).
    if hortus_vault::standalone_file_kind(candidate).is_some()
        || hortus_vault::standalone_file_kind(&canonical).is_some()
    {
        if let Some(root) = vault_root.filter(|value| !value.trim().is_empty())
            && let Some(relative) = hortus_vault::resolve_vault_relative_path(root, candidate)
        {
            return SourceLinkResolutionInfo {
                kind: "vault_note".into(),
                resolved_path: Some(canonical_str),
                vault_relative_path: Some(relative),
                heading: anchor.heading,
                start_line: anchor.start_line,
                end_line: anchor.end_line,
                column: anchor.column,
                reason: None,
                candidates: Vec::new(),
            };
        }
        return SourceLinkResolutionInfo {
            kind: "standalone_file".into(),
            resolved_path: Some(candidate_str),
            vault_relative_path: None,
            heading: anchor.heading,
            start_line: anchor.start_line,
            end_line: anchor.end_line,
            column: anchor.column,
            reason: None,
            candidates: Vec::new(),
        };
    }

    if !external_editor_configured
        && (has_unix_exec_bit(&metadata)
            || is_script_or_launcher_extension(candidate)
            || is_script_or_launcher_extension(&canonical))
    {
        return SourceLinkResolutionInfo {
            kind: "blocked_executable".into(),
            resolved_path: Some(canonical_str),
            vault_relative_path: None,
            heading: anchor.heading,
            start_line: anchor.start_line,
            end_line: anchor.end_line,
            column: anchor.column,
            reason: Some("executable_without_editor".into()),
            candidates: Vec::new(),
        };
    }

    SourceLinkResolutionInfo {
        kind: "external_file".into(),
        resolved_path: Some(canonical_str),
        vault_relative_path: None,
        heading: anchor.heading,
        start_line: anchor.start_line,
        end_line: anchor.end_line,
        column: anchor.column,
        reason: None,
        candidates: Vec::new(),
    }
}

fn extension_lower(path: &Path) -> Option<String> {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_ascii_lowercase())
}

fn is_bundle_or_binary_extension(path: &Path) -> bool {
    let Some(ext) = extension_lower(path) else {
        return false;
    };
    matches!(
        ext.as_str(),
        "app"
            | "pkg"
            | "mpkg"
            | "dmg"
            | "workflow"
            | "action"
            | "bundle"
            | "kext"
            | "plugin"
            | "xpc"
            | "prefpane"
            | "qlgenerator"
            | "scptd"
            | "scpt"
            | "exe"
            | "msi"
            | "dll"
            | "so"
            | "dylib"
            | "com"
            | "scr"
            | "pif"
            | "cpl"
            | "msc"
            | "appimage"
            | "deb"
            | "rpm"
            | "apk"
            | "ipa"
            | "elf"
            | "bin"
            | "out"
            | "o"
            | "a"
            | "class"
            | "pyc"
            | "pyo"
            | "wasm"
    )
}

fn is_script_or_launcher_extension(path: &Path) -> bool {
    let Some(ext) = extension_lower(path) else {
        return false;
    };
    matches!(
        ext.as_str(),
        "command"
            | "tool"
            | "scpt"
            | "scptd"
            | "applescript"
            | "sh"
            | "zsh"
            | "bash"
            | "fish"
            | "csh"
            | "tcsh"
            | "ksh"
            | "bat"
            | "cmd"
            | "ps1"
            | "vbs"
            | "vbe"
            | "wsf"
            | "wsh"
            | "jar"
            | "jnlp"
            | "desktop"
            | "terminal"
    )
}

fn has_unix_exec_bit(metadata: &fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        let _ = metadata;
        false
    }
}

fn has_binary_executable_magic(path: &Path, metadata: &fs::Metadata) -> bool {
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let mut header = [0u8; 512];
    let Ok(read) = file.read(&mut header) else {
        return false;
    };
    let sample = &header[..read];
    if sample.len() >= 4 {
        let magic = &sample[..4];
        // Mach-O (32/64 BE/LE), Universal Mach-O / Java class, ELF, WebAssembly.
        if matches!(
            magic,
            [0xfe, 0xed, 0xfa, 0xce]
                | [0xce, 0xfa, 0xed, 0xfe]
                | [0xfe, 0xed, 0xfa, 0xcf]
                | [0xcf, 0xfa, 0xed, 0xfe]
                | [0xca, 0xfe, 0xba, 0xbe]
                | [0xbe, 0xba, 0xfe, 0xca]
                | [0xca, 0xfe, 0xba, 0xbf]
                | [0xbf, 0xba, 0xfe, 0xca]
                | [0x7f, b'E', b'L', b'F']
                | [0x00, b'a', b's', b'm']
        ) {
            return true;
        }
    }
    // Windows PE/MZ header with binary content.
    if sample.len() >= 2 && &sample[..2] == b"MZ" && sample.contains(&0) {
        return true;
    }
    // Extensionless or arbitrary binary with Unix executable bit set.
    if has_unix_exec_bit(metadata) && sample.contains(&0) {
        return true;
    }
    false
}

/// Finds non-hidden, non-symlink files inside `vault_root` matching `file_name` (case-insensitive).
fn find_vault_companion_files(vault_root: &Path, file_name: &str) -> Vec<String> {
    let mut matches = Vec::new();
    let mut stack = vec![vault_root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if name.starts_with('.') || name == "node_modules" {
                continue;
            }
            if meta.is_dir() {
                stack.push(path);
            } else if meta.is_file()
                && name.eq_ignore_ascii_case(file_name)
                && let Ok(rel) = path.strip_prefix(vault_root)
            {
                matches.push(
                    rel.to_string_lossy()
                        .replace(std::path::MAIN_SEPARATOR, "/"),
                );
            }
        }
    }
    matches.sort();
    matches
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::WorkspaceCore;
    use std::fs;
    use tempfile::tempdir;

    fn set_exec(path: &Path) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    #[test]
    fn classifies_all_ten_supported_formats_and_external_code_files() {
        let root = tempdir().unwrap();
        let vault_dir = root.path().join("vault");
        let outside_dir = root.path().join("outside");
        fs::create_dir_all(&vault_dir).unwrap();
        fs::create_dir_all(&outside_dir).unwrap();

        let source_note = vault_dir.join("index.md");
        fs::write(&source_note, "# Index\n").unwrap();
        let vault_str = vault_dir.to_string_lossy().into_owned();
        let source_str = source_note.to_string_lossy().into_owned();

        // All 13 supported extensions (10 formats) inside vault -> vault_note.
        for ext in [
            "md", "markdown", "mkd", "mdown", "mkdn", "mmd", "txt", "yaml", "yml", "toml", "json",
            "csv", "tsv",
        ] {
            let name = format!("sample.{ext}");
            fs::write(vault_dir.join(&name), "line1\nline2\n").unwrap();
            let res = resolve_source_link(
                format!("{name}#L2"),
                source_str.clone(),
                Some(vault_str.clone()),
                false,
            );
            assert_eq!(res.kind, "vault_note", "expected vault_note for .{ext}");
            assert_eq!(res.vault_relative_path.as_deref(), Some(name.as_str()));
            assert_eq!(res.start_line, Some(2));
        }

        // Supported format outside vault (`../outside/ext.md#L10-L20`) -> standalone_file.
        let outside_md = outside_dir.join("ext.md");
        fs::write(&outside_md, "# Outside\n").unwrap();
        let out_res = resolve_source_link(
            "../outside/ext.md#L10-L20".into(),
            source_str.clone(),
            Some(vault_str.clone()),
            false,
        );
        assert_eq!(out_res.kind, "standalone_file");
        assert_eq!(out_res.start_line, Some(10));
        assert_eq!(out_res.end_line, Some(20));

        // Standalone context (no vault_root) -> standalone_file.
        let standalone_res =
            resolve_source_link("sample.toml:3:2".into(), source_str.clone(), None, false);
        assert_eq!(standalone_res.kind, "standalone_file");
        assert_eq!(standalone_res.start_line, Some(3));
        assert_eq!(standalone_res.column, Some(2));

        // Unsupported code files -> external_file (never opened inside Hortus).
        for code_file in ["main.rs", "App.swift", "helper.py", "index.ts"] {
            fs::write(outside_dir.join(code_file), "fn main() {}\n").unwrap();
            let res = resolve_source_link(
                format!("../outside/{code_file}#L42"),
                source_str.clone(),
                Some(vault_str.clone()),
                false,
            );
            assert_eq!(
                res.kind, "external_file",
                "expected external_file for {code_file}"
            );
            assert_eq!(res.start_line, Some(42));
        }

        // Missing file and directory classification.
        let missing = resolve_source_link(
            "missing.rs#L1".into(),
            source_str.clone(),
            Some(vault_str.clone()),
            false,
        );
        assert_eq!(missing.kind, "not_found");

        let dir_res = resolve_source_link("../outside".into(), source_str, Some(vault_str), false);
        assert_eq!(dir_res.kind, "not_a_file");
    }

    #[test]
    fn rejects_binary_headers_before_classifying_supported_text_formats() {
        let dir = tempdir().unwrap();
        let source = dir.path().join("note.md");
        fs::write(&source, "# Test\n").unwrap();
        fs::write(dir.path().join("native.txt"), [0xcf, 0xfa, 0xed, 0xfe]).unwrap();
        fs::write(dir.path().join("linux.md"), b"\x7fELF").unwrap();
        let source = source.to_string_lossy().into_owned();
        let root = dir.path().to_string_lossy().into_owned();

        for name in ["native.txt", "linux.md"] {
            for configured in [false, true] {
                for vault in [None, Some(root.clone())] {
                    let resolution =
                        resolve_source_link(name.into(), source.clone(), vault, configured);
                    assert_eq!(resolution.kind, "blocked_executable", "{name}");
                    assert_eq!(resolution.reason.as_deref(), Some("binary_or_bundle"));
                }
            }
        }
    }

    #[test]
    fn enforces_executable_security_guardrail_matrix() {
        let dir = tempdir().unwrap();
        let source = dir.path().join("note.md");
        fs::write(&source, "# Test\n").unwrap();
        let source_str = source.to_string_lossy().into_owned();

        // 1. Bundles / installers / binaries: ALWAYS blocked even when external editor IS configured.
        let app_bundle = dir.path().join("Evil.app");
        fs::create_dir_all(&app_bundle).unwrap();
        let pkg = dir.path().join("Install.pkg");
        fs::write(&pkg, "x").unwrap();
        let dmg = dir.path().join("Disk.dmg");
        fs::write(&dmg, "x").unwrap();
        let exe = dir.path().join("tool.exe");
        fs::write(&exe, b"MZ\x90\x00binary").unwrap();
        let macho = dir.path().join("native_bin");
        fs::write(&macho, [0xcf, 0xfa, 0xed, 0xfe, 0x00, 0x00]).unwrap();
        let elf = dir.path().join("linux_bin");
        fs::write(&elf, [0x7f, b'E', b'L', b'F', 0x02, 0x01]).unwrap();
        let extless_bin = dir.path().join("compiled");
        fs::write(&extless_bin, b"abc\0def").unwrap();
        set_exec(&extless_bin);

        for name in [
            "Evil.app",
            "Install.pkg",
            "Disk.dmg",
            "tool.exe",
            "native_bin",
            "linux_bin",
            "compiled",
        ] {
            for configured in [false, true] {
                let res = resolve_source_link(name.into(), source_str.clone(), None, configured);
                assert_eq!(
                    res.kind, "blocked_executable",
                    "{name} must be blocked when configured={configured}"
                );
                assert_eq!(res.reason.as_deref(), Some("binary_or_bundle"));
            }
        }

        // 2. Text scripts & +x files: blocked without external editor, allowed with external editor.
        let exec_sh = dir.path().join("build.sh");
        fs::write(&exec_sh, "#!/bin/sh\necho hi\n").unwrap();
        set_exec(&exec_sh);

        let exec_py = dir.path().join("run.py");
        fs::write(&exec_py, "#!/usr/bin/env python3\nprint('hi')\n").unwrap();
        set_exec(&exec_py);

        let non_exec_cmd = dir.path().join("launch.command");
        fs::write(&non_exec_cmd, "#!/bin/sh\n").unwrap();

        let non_exec_tool = dir.path().join("helper.tool");
        fs::write(&non_exec_tool, "#!/bin/sh\n").unwrap();

        let non_exec_sh = dir.path().join("plain.sh");
        fs::write(&non_exec_sh, "echo ok\n").unwrap();

        for name in [
            "build.sh",
            "run.py",
            "launch.command",
            "helper.tool",
            "plain.sh",
        ] {
            let blocked = resolve_source_link(name.into(), source_str.clone(), None, false);
            assert_eq!(
                blocked.kind, "blocked_executable",
                "{name} must be blocked without external editor"
            );
            assert_eq!(blocked.reason.as_deref(), Some("executable_without_editor"));

            let allowed = resolve_source_link(name.into(), source_str.clone(), None, true);
            assert_eq!(
                allowed.kind, "external_file",
                "{name} must be allowed as external_file when external editor is configured"
            );
        }

        // 3. Non-executable source file allowed even without external editor (safe system fallback).
        let safe_rs = dir.path().join("safe.rs");
        fs::write(&safe_rs, "fn ok() {}\n").unwrap();
        let safe = resolve_source_link("safe.rs#L1".into(), source_str, None, false);
        assert_eq!(safe.kind, "external_file");
    }

    #[test]
    fn vault_wiki_source_link_resolves_notes_line_anchors_and_companion_files() {
        let dir = tempdir().unwrap();
        let cfg = dir.path().join("cfg");
        let cache = dir.path().join("cache");
        let vault_dir = dir.path().join("vault");
        fs::create_dir_all(vault_dir.join("sub")).unwrap();
        fs::write(vault_dir.join("index.md"), "# Index\n[[guide#L12]]\n").unwrap();
        fs::write(vault_dir.join("guide.md"), "# Guide\nbody\n").unwrap();
        fs::write(vault_dir.join("sub/config.toml"), "key = 1\n").unwrap();

        let core = WorkspaceCore::in_directories(
            cfg.to_string_lossy().into_owned(),
            cache.to_string_lossy().into_owned(),
        )
        .unwrap();
        let handle = core
            .open_vault(vault_dir.to_string_lossy().into_owned())
            .unwrap();
        handle.index_paths(
            vec![
                "index.md".into(),
                "guide.md".into(),
                "sub/config.toml".into(),
            ],
            vec![],
        );

        let note_line = handle.resolve_wiki_source_link(
            "index.md".into(),
            "guide".into(),
            Some("L12-L20".into()),
            false,
        );
        assert_eq!(note_line.kind, "vault_note");
        assert_eq!(note_line.vault_relative_path.as_deref(), Some("guide.md"));
        assert_eq!(note_line.start_line, Some(12));
        assert_eq!(note_line.end_line, Some(20));

        let colon_note =
            handle.resolve_wiki_source_link("index.md".into(), "guide:8".into(), None, false);
        assert_eq!(colon_note.kind, "vault_note");
        assert_eq!(colon_note.vault_relative_path.as_deref(), Some("guide.md"));
        assert_eq!(colon_note.start_line, Some(8));

        // An indexed note can be replaced on disk before the index refreshes.
        fs::write(vault_dir.join("guide.md"), b"\x7fELF").unwrap();
        for configured in [false, true] {
            let replaced = handle.resolve_wiki_source_link(
                "index.md".into(),
                "guide".into(),
                Some("L8".into()),
                configured,
            );
            assert_eq!(replaced.kind, "blocked_executable");
            assert_eq!(replaced.reason.as_deref(), Some("binary_or_bundle"));
        }

        let companion = handle.resolve_wiki_source_link(
            "index.md".into(),
            "config.toml".into(),
            Some("L1".into()),
            false,
        );
        assert_eq!(companion.kind, "vault_note");
        assert_eq!(
            companion.vault_relative_path.as_deref(),
            Some("sub/config.toml")
        );
        assert_eq!(companion.start_line, Some(1));

        let same_doc =
            handle.resolve_wiki_source_link("index.md".into(), "".into(), Some("L5".into()), false);
        assert_eq!(same_doc.kind, "same_document");
        assert_eq!(same_doc.start_line, Some(5));
    }

    #[test]
    fn workspace_core_external_editor_round_trip_and_launch_prep() {
        let dir = tempdir().unwrap();
        let cfg = dir.path().join("cfg");
        let cache = dir.path().join("cache");
        let bin_dir = dir.path().join("bin");
        fs::create_dir_all(&bin_dir).unwrap();
        let fake_code = bin_dir.join("code");
        fs::write(&fake_code, "#!/bin/sh\nexit 0\n").unwrap();
        set_exec(&fake_code);

        let core = WorkspaceCore::in_directories(
            cfg.to_string_lossy().into_owned(),
            cache.to_string_lossy().into_owned(),
        )
        .unwrap();

        assert!(external_editor_presets().len() >= 5);
        assert!(!core.external_editor_config().unwrap().configured);

        let before = core.editable_config_structured().unwrap();
        let saved = core
            .save_editable_config_with_editor(
                EditableConfigInputInfo {
                    font_size: before.font_size,
                    default_view: before.default_view,
                    body_font: before.body_font,
                    code_font: before.code_font,
                    terminal_font: before.terminal_font,
                    agent_command: None,
                    agent_args: vec![],
                },
                vec![],
                None,
                ExternalEditorConfigInfo {
                    preset: Some("vscode".into()),
                    command: Some("code".into()),
                    args: vec!["--goto".into(), "{file}:{line}:{col}".into()],
                    configured: true,
                },
                Some(before.digest),
            )
            .unwrap();
        assert!(!saved.digest.is_empty());

        let loaded = core.external_editor_config().unwrap();
        assert!(loaded.configured);
        assert_eq!(loaded.preset.as_deref(), Some("vscode"));

        let login_path = bin_dir.to_string_lossy().into_owned();
        let probe = core.probe_external_editor(loaded, Some(login_path.clone()));
        assert!(probe.available);
        assert!(probe.executable.is_some());

        let launch = core
            .prepare_external_editor_launch(
                "/tmp/example.rs".into(),
                Some(42),
                Some(50),
                Some(7),
                Some(login_path),
            )
            .unwrap();
        assert_eq!(launch.args, vec!["--goto", "/tmp/example.rs:42:7"]);
    }
}
