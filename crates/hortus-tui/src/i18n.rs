// Hortus - Terminal native workspace frontend
// Copyright (C) 2026  groundgrounder
// SPDX-License-Identifier: AGPL-3.0-only

//! Centralized bilingual copy for the terminal frontend.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Lang {
    #[default]
    En,
    Zh,
}

impl Lang {
    pub fn from_env() -> Self {
        for var in ["LC_ALL", "LC_MESSAGES", "LANG"] {
            if let Ok(val) = std::env::var(var) {
                let lower = val.trim().to_ascii_lowercase();
                if lower.starts_with("zh") {
                    return Self::Zh;
                }
                if !lower.is_empty() && lower != "c" && lower != "posix" {
                    return Self::En;
                }
            }
        }
        Self::En
    }

    pub fn parse(value: &str) -> Result<Self, String> {
        match value.trim().to_ascii_lowercase().as_str() {
            "en" | "en-us" | "en_us" => Ok(Self::En),
            "zh" | "zh-cn" | "zh_cn" | "zh-hans" => Ok(Self::Zh),
            other => Err(format!("invalid --lang value {other}; expected en or zh")),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    ModeRead,
    ModeEdit,
    ModeSource,
    EncodingUtf8,
    DrawerCloseHint,
    DrawerHeaderDiagram,
    DrawerHeaderMath,
    DrawerHeaderFrontmatter,
    DiagramErrorPrefix,
    MathErrorPrefix,
    StatusSaved,
    StatusSaveFailed,
    StatusConflict,
    StatusMissing,
    StatusModified,
    StatusSwitchedFile,
    StatusSettings,
    StatusCloseDirtyPrompt,
    StatusReloadedConfig,
    StatusReloadedTheme,
    StatusUpgradedFolder,
    StatusLinkBroken,
    StatusLinkAmbiguous,
    StatusRestoredFile,
    StatusRestoreFailed,
    StatusSnapshotUnavailable,
    StatusHistorySkippedVault,
    StatusJumpedHeading,
    EmptyFolder,
    FileSwitcherTitle,
    FileSwitcherEmpty,
    FileSwitcherHint,
    UnsupportedDiagram,
    // Left rail tabs and content
    LeftTabFiles,
    LeftTabSearch,
    LeftTabTags,
    SearchPlaceholder,
    SearchEmpty,
    TagsEmpty,
    FilesEmpty,
    TagFilterClear,
    // Right rail tabs and content
    RightTabOutline,
    RightTabBacklinks,
    RightTabChanges,
    RightTabAgent,
    OutlineEmpty,
    BacklinksEmpty,
    ChangesEmpty,
    ChangesRestoreAction,
    ChangesUnavailable,
    AgentReadyTitle,
    AgentReadyNote,
    AgentNoProfile,
    AgentOpenSettingsAction,
    // Top bars
    TabQuickOpenAction,
    StandaloneBannerLabel,
    StandaloneOpenFolderAction,
    // Quick open palette
    QuickOpenTitle,
    QuickOpenPlaceholder,
    QuickOpenEmpty,
    QuickOpenCmdSettings,
    QuickOpenCmdSettingsHint,
    QuickOpenCmdConfig,
    QuickOpenCmdConfigHint,
    CloseEscAction,
    DoneEscAction,
    // Diagram viewer modal
    DiagramViewerTitle,
    DiagramViewerZoomOut,
    DiagramViewerZoomIn,
    DiagramViewerHint,
    // Settings panel
    SettingsTitle,
    SettingsTabAppearance,
    SettingsTabEditor,
    SettingsTabAgent,
    SettingsOpenConfigToml,
    SettingsLabelTheme,
    SettingsLabelColorMode,
    SettingsModeDark,
    SettingsModeLight,
    SettingsThemeAnsi,
    SettingsLabelCustomTheme,
    SettingsCustomizeAction,
    SettingsFootAppearance,
    SettingsLabelDefaultView,
    SettingsLabelGraphics,
    SettingsGraphicsImage,
    SettingsGraphicsAscii,
    SettingsLabelHeadingScale,
    SettingsHeadingScaled,
    SettingsHeadingUniform,
    SettingsLabelConfigDir,
    SettingsFootEditor,
    SettingsLabelProfile,
    SettingsProfileAnthropic,
    SettingsProfileOpenAi,
    SettingsLabelBaseUrl,
    SettingsLabelApiKey,
    SettingsLabelCommand,
    SettingsShowKeyAction,
    SettingsHideKeyAction,
    SettingsTestConnectionAction,
    SettingsLabelMcp,
    SettingsMcpReadOnly,
    SettingsCopyMcpAction,
    SettingsMcpCopied,
    SettingsFootAgent,
    SettingsSavedConfig,
    SettingsSavedKey,
    SettingsKeyCleared,
    SettingsKeySaveFailed,
    SettingsInvalidUrl,
    SettingsConfigSaveFailed,
    SettingsTestAuthRequired,
    SettingsTestRateLimited,
    SettingsTestNetworkError,
    SettingsTestTimeout,
    SettingsTestInvalidConfig,
    SettingsTestFailed,
    SettingsCliHint,
    SettingsKeyPlaceholder,
    SettingsUrlPlaceholder,
    SettingsOpenCustomFailed,
    TabUntitled,
    StatusConfigIgnored,
    StatusThemeWarning,
    StatusUpgradeFailed,
    StatusOpenConfigFailed,
    StatusReloadFailed,
    SettingsCustomThemeDefaultPath,
    SettingsConfigDirDefaultPath,
    AgentRoleUser,
    AgentRoleAssistant,
    AgentEffortLabel,
    AgentEffortDefault,
    AgentEffortLow,
    AgentEffortMedium,
    AgentEffortHigh,
    AgentEffortBuiltIn,
    AgentPermAsk,
    AgentPermReadOnly,
    AgentPermAuto,
    AgentPickerModelTitle,
    AgentPickerEffortTitle,
    AgentPickerRefreshModels,
    AgentPickerRefreshing,
    AgentPickerRefreshed,
    AgentPickerCollapse,
    AgentModelKindLocal,
    AgentModelKindAnthropic,
    AgentModelKindOpenAi,
    AgentModelKindAcp,
    AgentModelKindCodex,
    AgentModelKindCli,
    AgentPromptPlaceholder,
    AgentSlashModelDesc,
    AgentSlashThinkDesc,
    AgentSlashModeDesc,
    AgentSlashClearDesc,
    AgentSlashSettingsDesc,
    AgentApprovalAllowOnce,
    AgentApprovalAllowAlways,
    AgentApprovalDeny,
    AgentMissingApiKey,
    AgentSnapshotRequired,
    AgentTurnCancelled,
    AgentErrAuthRequired,
    AgentErrRateLimited,
    AgentErrNetwork,
    AgentErrTimeout,
    AgentErrInvalidConfig,
    AgentErrToolsUnsupported,
    AgentErrProtocol,
    AgentErrTurnBusy,
    AgentErrApprovalExpired,
    AgentErrClosed,
    AgentErrStepLimit,
    AgentErrSpawnFailed,
    AgentErrUnsupported,
    AgentErrRefreshFailed,
    AgentStatusDiskUpdatedDirty,
    AgentStatusCleared,
    AgentStatusModelsCacheFailed,
}

pub fn tr(lang: Lang, key: Key) -> &'static str {
    match (lang, key) {
        (Lang::En, Key::ModeRead) => "Read",
        (Lang::Zh, Key::ModeRead) => "阅读",

        (Lang::En, Key::ModeEdit) => "Edit",
        (Lang::Zh, Key::ModeEdit) => "编辑",

        (Lang::En, Key::ModeSource) => "Source",
        (Lang::Zh, Key::ModeSource) => "源码",

        (Lang::En, Key::EncodingUtf8) => "UTF-8",
        (Lang::Zh, Key::EncodingUtf8) => "UTF-8",

        (Lang::En, Key::DrawerCloseHint) => "Esc to collapse",
        (Lang::Zh, Key::DrawerCloseHint) => "按 Esc 收起",

        (Lang::En, Key::DrawerHeaderDiagram) => "Diagram source",
        (Lang::Zh, Key::DrawerHeaderDiagram) => "图表源码",

        (Lang::En, Key::DrawerHeaderMath) => "Formula source",
        (Lang::Zh, Key::DrawerHeaderMath) => "公式源码",

        (Lang::En, Key::DrawerHeaderFrontmatter) => "Properties",
        (Lang::Zh, Key::DrawerHeaderFrontmatter) => "属性",

        (Lang::En, Key::DiagramErrorPrefix) => "Diagram syntax issue",
        (Lang::Zh, Key::DiagramErrorPrefix) => "图表语法问题",

        (Lang::En, Key::MathErrorPrefix) => "Formula syntax issue",
        (Lang::Zh, Key::MathErrorPrefix) => "公式语法问题",

        (Lang::En, Key::StatusSaved) => "Saved",
        (Lang::Zh, Key::StatusSaved) => "已保存",

        (Lang::En, Key::StatusSaveFailed) => "Save failed",
        (Lang::Zh, Key::StatusSaveFailed) => "保存失败",

        (Lang::En, Key::StatusConflict) => "File changed on disk",
        (Lang::Zh, Key::StatusConflict) => "文件已在磁盘改动",

        (Lang::En, Key::StatusMissing) => "File missing on disk",
        (Lang::Zh, Key::StatusMissing) => "磁盘上找不到文件",

        (Lang::En, Key::StatusModified) => "[+]",
        (Lang::Zh, Key::StatusModified) => "[+]",

        (Lang::En, Key::StatusSwitchedFile) => "Opened",
        (Lang::Zh, Key::StatusSwitchedFile) => "已打开",

        (Lang::En, Key::StatusSettings) => "Settings",
        (Lang::Zh, Key::StatusSettings) => "设置",

        (Lang::En, Key::StatusCloseDirtyPrompt) => "Unsaved changes · press Ctrl+W again to close",
        (Lang::Zh, Key::StatusCloseDirtyPrompt) => "有未保存内容 · 再按 Ctrl+W 关闭",

        (Lang::En, Key::StatusReloadedConfig) => "Reloaded config.toml",
        (Lang::Zh, Key::StatusReloadedConfig) => "已重载 config.toml",

        (Lang::En, Key::StatusReloadedTheme) => "Reloaded custom theme",
        (Lang::Zh, Key::StatusReloadedTheme) => "已重载自定义主题",

        (Lang::En, Key::StatusUpgradedFolder) => "Opened containing folder",
        (Lang::Zh, Key::StatusUpgradedFolder) => "已打开所在文件夹",

        (Lang::En, Key::StatusLinkBroken) => "Linked note not found",
        (Lang::Zh, Key::StatusLinkBroken) => "未找到链接目标",

        (Lang::En, Key::StatusLinkAmbiguous) => "Multiple notes match this link",
        (Lang::Zh, Key::StatusLinkAmbiguous) => "多个笔记匹配此链接",

        (Lang::En, Key::StatusRestoredFile) => "Restored",
        (Lang::Zh, Key::StatusRestoredFile) => "已恢复",

        (Lang::En, Key::StatusRestoreFailed) => "Restore failed",
        (Lang::Zh, Key::StatusRestoreFailed) => "恢复失败",

        (Lang::En, Key::StatusSnapshotUnavailable) => "Session snapshot unavailable",
        (Lang::Zh, Key::StatusSnapshotUnavailable) => "会话快照不可用",

        (Lang::En, Key::StatusHistorySkippedVault) => "State directory inside folder",
        (Lang::Zh, Key::StatusHistorySkippedVault) => "数据目录位于当前文件夹内",

        (Lang::En, Key::StatusJumpedHeading) => "Jumped to heading",
        (Lang::Zh, Key::StatusJumpedHeading) => "已定位标题",

        (Lang::En, Key::EmptyFolder) => "No supported notes in this folder",
        (Lang::Zh, Key::EmptyFolder) => "当前文件夹没有受支持的笔记",

        (Lang::En, Key::FileSwitcherTitle) => "Open file",
        (Lang::Zh, Key::FileSwitcherTitle) => "切换文件",

        (Lang::En, Key::FileSwitcherEmpty) => "No matching files",
        (Lang::Zh, Key::FileSwitcherEmpty) => "暂无匹配文件",

        (Lang::En, Key::FileSwitcherHint) => "Enter open · Esc cancel",
        (Lang::Zh, Key::FileSwitcherHint) => "Enter 打开 · Esc 取消",

        (Lang::En, Key::UnsupportedDiagram) => "Diagram preview unavailable",
        (Lang::Zh, Key::UnsupportedDiagram) => "当前图表暂不支持预览",

        (Lang::En, Key::LeftTabFiles) => "Files",
        (Lang::Zh, Key::LeftTabFiles) => "文件",

        (Lang::En, Key::LeftTabSearch) => "Search",
        (Lang::Zh, Key::LeftTabSearch) => "搜索",

        (Lang::En, Key::LeftTabTags) => "Tags",
        (Lang::Zh, Key::LeftTabTags) => "标签",

        (Lang::En, Key::SearchPlaceholder) => "Search notes…",
        (Lang::Zh, Key::SearchPlaceholder) => "搜索全文…",

        (Lang::En, Key::SearchEmpty) => "No matching content",
        (Lang::Zh, Key::SearchEmpty) => "暂无匹配内容",

        (Lang::En, Key::TagsEmpty) => "No tags",
        (Lang::Zh, Key::TagsEmpty) => "暂无标签",

        (Lang::En, Key::FilesEmpty) => "No matching files",
        (Lang::Zh, Key::FilesEmpty) => "暂无匹配文件",

        (Lang::En, Key::TagFilterClear) => "Clear",
        (Lang::Zh, Key::TagFilterClear) => "清除",

        (Lang::En, Key::RightTabOutline) => "Outline",
        (Lang::Zh, Key::RightTabOutline) => "大纲",

        (Lang::En, Key::RightTabBacklinks) => "Backlinks",
        (Lang::Zh, Key::RightTabBacklinks) => "反链",

        (Lang::En, Key::RightTabChanges) => "Changes",
        (Lang::Zh, Key::RightTabChanges) => "改动",

        (Lang::En, Key::RightTabAgent) => "Agent",
        (Lang::Zh, Key::RightTabAgent) => "Agent",

        (Lang::En, Key::OutlineEmpty) => "No headings",
        (Lang::Zh, Key::OutlineEmpty) => "暂无标题",

        (Lang::En, Key::BacklinksEmpty) => "No backlinks",
        (Lang::Zh, Key::BacklinksEmpty) => "暂无反向链接",

        (Lang::En, Key::ChangesEmpty) => "No unreviewed changes",
        (Lang::Zh, Key::ChangesEmpty) => "暂无未审阅改动",

        (Lang::En, Key::ChangesRestoreAction) => "Restore",
        (Lang::Zh, Key::ChangesRestoreAction) => "恢复",

        (Lang::En, Key::ChangesUnavailable) => "Change tracking unavailable",
        (Lang::Zh, Key::ChangesUnavailable) => "暂无法追踪改动",

        (Lang::En, Key::AgentReadyTitle) => "Agent ready",
        (Lang::Zh, Key::AgentReadyTitle) => "Agent 已就绪",

        (Lang::En, Key::AgentReadyNote) => "Configure profiles in Settings.",
        (Lang::Zh, Key::AgentReadyNote) => "请在设置中管理配置档。",

        (Lang::En, Key::AgentNoProfile) => "No configured profile",
        (Lang::Zh, Key::AgentNoProfile) => "暂未配置",

        (Lang::En, Key::AgentOpenSettingsAction) => "Open settings",
        (Lang::Zh, Key::AgentOpenSettingsAction) => "打开设置",

        (Lang::En, Key::TabQuickOpenAction) => "Quick open",
        (Lang::Zh, Key::TabQuickOpenAction) => "快速打开",

        (Lang::En, Key::StandaloneBannerLabel) => "Standalone file · Folder session off",
        (Lang::Zh, Key::StandaloneBannerLabel) => "单文件模式 · 不记录文件夹会话",

        (Lang::En, Key::StandaloneOpenFolderAction) => "Open containing folder",
        (Lang::Zh, Key::StandaloneOpenFolderAction) => "打开所在文件夹",

        (Lang::En, Key::QuickOpenTitle) => "Quick open",
        (Lang::Zh, Key::QuickOpenTitle) => "快速打开",

        (Lang::En, Key::QuickOpenPlaceholder) => "Type filename or heading…",
        (Lang::Zh, Key::QuickOpenPlaceholder) => "输入文件名或标题…",

        (Lang::En, Key::QuickOpenEmpty) => "No matching items",
        (Lang::Zh, Key::QuickOpenEmpty) => "暂无匹配项",

        (Lang::En, Key::QuickOpenCmdSettings) => "Open settings",
        (Lang::Zh, Key::QuickOpenCmdSettings) => "打开设置",

        (Lang::En, Key::QuickOpenCmdSettingsHint) => "Ctrl+,",
        (Lang::Zh, Key::QuickOpenCmdSettingsHint) => "Ctrl+,",

        (Lang::En, Key::QuickOpenCmdConfig) => "Edit config.toml",
        (Lang::Zh, Key::QuickOpenCmdConfig) => "编辑 config.toml",

        (Lang::En, Key::QuickOpenCmdConfigHint) => "config.toml",
        (Lang::Zh, Key::QuickOpenCmdConfigHint) => "config.toml",

        (Lang::En, Key::CloseEscAction) => "Close Esc",
        (Lang::Zh, Key::CloseEscAction) => "关闭 Esc",

        (Lang::En, Key::DoneEscAction) => "Done Esc",
        (Lang::Zh, Key::DoneEscAction) => "完成 Esc",

        (Lang::En, Key::DiagramViewerTitle) => "View diagram",
        (Lang::Zh, Key::DiagramViewerTitle) => "查看图表",

        (Lang::En, Key::DiagramViewerZoomOut) => "Zoom out",
        (Lang::Zh, Key::DiagramViewerZoomOut) => "缩小",

        (Lang::En, Key::DiagramViewerZoomIn) => "Zoom in",
        (Lang::Zh, Key::DiagramViewerZoomIn) => "放大",

        (Lang::En, Key::DiagramViewerHint) => "+ / - zoom · Arrows pan · Esc close",
        (Lang::Zh, Key::DiagramViewerHint) => "+ - 缩放 · 方向键平移 · Esc 关闭",

        (Lang::En, Key::SettingsTitle) => "Settings",
        (Lang::Zh, Key::SettingsTitle) => "设置",

        (Lang::En, Key::SettingsTabAppearance) => "Appearance",
        (Lang::Zh, Key::SettingsTabAppearance) => "外观",

        (Lang::En, Key::SettingsTabEditor) => "Editor",
        (Lang::Zh, Key::SettingsTabEditor) => "编辑器",

        (Lang::En, Key::SettingsTabAgent) => "Agent",
        (Lang::Zh, Key::SettingsTabAgent) => "Agent",

        (Lang::En, Key::SettingsOpenConfigToml) => "Edit config.toml",
        (Lang::Zh, Key::SettingsOpenConfigToml) => "编辑 config.toml",

        (Lang::En, Key::SettingsLabelTheme) => "Theme",
        (Lang::Zh, Key::SettingsLabelTheme) => "色彩主题",

        (Lang::En, Key::SettingsLabelColorMode) => "Color mode",
        (Lang::Zh, Key::SettingsLabelColorMode) => "明暗模式",

        (Lang::En, Key::SettingsModeDark) => "Dark",
        (Lang::Zh, Key::SettingsModeDark) => "深色",

        (Lang::En, Key::SettingsModeLight) => "Light",
        (Lang::Zh, Key::SettingsModeLight) => "浅色",

        (Lang::En, Key::SettingsThemeAnsi) => "Terminal 16 colors · ansi",
        (Lang::Zh, Key::SettingsThemeAnsi) => "终端 16 色 · ansi",

        (Lang::En, Key::SettingsLabelCustomTheme) => "Custom theme",
        (Lang::Zh, Key::SettingsLabelCustomTheme) => "自定义主题",

        (Lang::En, Key::SettingsCustomizeAction) => "Edit theme file",
        (Lang::Zh, Key::SettingsCustomizeAction) => "自定义配色",

        (Lang::En, Key::SettingsFootAppearance) => {
            "Changes apply right away and save to config.toml."
        }
        (Lang::Zh, Key::SettingsFootAppearance) => "修改立即生效，保留原有注释写回 config.toml。",

        (Lang::En, Key::SettingsLabelDefaultView) => "Default view",
        (Lang::Zh, Key::SettingsLabelDefaultView) => "默认视图",

        (Lang::En, Key::SettingsLabelGraphics) => "Diagrams",
        (Lang::Zh, Key::SettingsLabelGraphics) => "图表显示",

        (Lang::En, Key::SettingsGraphicsImage) => "Graphic",
        (Lang::Zh, Key::SettingsGraphicsImage) => "图形渲染",

        (Lang::En, Key::SettingsGraphicsAscii) => "Plain text",
        (Lang::Zh, Key::SettingsGraphicsAscii) => "纯字符",

        (Lang::En, Key::SettingsLabelHeadingScale) => "Heading size",
        (Lang::Zh, Key::SettingsLabelHeadingScale) => "标题字号",

        (Lang::En, Key::SettingsHeadingScaled) => "Scaled by level",
        (Lang::Zh, Key::SettingsHeadingScaled) => "按层级放大",

        (Lang::En, Key::SettingsHeadingUniform) => "Uniform size",
        (Lang::Zh, Key::SettingsHeadingUniform) => "统一字号",

        (Lang::En, Key::SettingsLabelConfigDir) => "Config dir",
        (Lang::Zh, Key::SettingsLabelConfigDir) => "配置目录",

        (Lang::En, Key::SettingsFootEditor) => {
            "All settings live in the config directory, never in your note folder."
        }
        (Lang::Zh, Key::SettingsFootEditor) => {
            "所有设置保存在配置目录，不在笔记文件夹创建隐藏文件。"
        }

        (Lang::En, Key::SettingsLabelProfile) => "Profile",
        (Lang::Zh, Key::SettingsLabelProfile) => "配置档",

        (Lang::En, Key::SettingsProfileAnthropic) => "Anthropic API",
        (Lang::Zh, Key::SettingsProfileAnthropic) => "Anthropic API",

        (Lang::En, Key::SettingsProfileOpenAi) => "OpenAI compatible",
        (Lang::Zh, Key::SettingsProfileOpenAi) => "OpenAI 兼容",

        (Lang::En, Key::SettingsLabelBaseUrl) => "Endpoint",
        (Lang::Zh, Key::SettingsLabelBaseUrl) => "接口地址",

        (Lang::En, Key::SettingsLabelApiKey) => "API key",
        (Lang::Zh, Key::SettingsLabelApiKey) => "API 密钥",

        (Lang::En, Key::SettingsLabelCommand) => "Command",
        (Lang::Zh, Key::SettingsLabelCommand) => "启动命令",

        (Lang::En, Key::SettingsShowKeyAction) => "Show",
        (Lang::Zh, Key::SettingsShowKeyAction) => "显示",

        (Lang::En, Key::SettingsHideKeyAction) => "Hide",
        (Lang::Zh, Key::SettingsHideKeyAction) => "隐藏",

        (Lang::En, Key::SettingsTestConnectionAction) => "Test connection",
        (Lang::Zh, Key::SettingsTestConnectionAction) => "测试连接",

        (Lang::En, Key::SettingsLabelMcp) => "MCP server",
        (Lang::Zh, Key::SettingsLabelMcp) => "MCP 服务",

        (Lang::En, Key::SettingsMcpReadOnly) => "hortus mcp (read-only)",
        (Lang::Zh, Key::SettingsMcpReadOnly) => "hortus mcp（只读）",

        (Lang::En, Key::SettingsCopyMcpAction) => "Copy config",
        (Lang::Zh, Key::SettingsCopyMcpAction) => "复制配置",

        (Lang::En, Key::SettingsMcpCopied) => "Copied MCP config",
        (Lang::Zh, Key::SettingsMcpCopied) => "已复制 MCP 配置",

        (Lang::En, Key::SettingsFootAgent) => {
            "API keys stay in the local private credential store, never in config.toml."
        }
        (Lang::Zh, Key::SettingsFootAgent) => {
            "API 密钥保存在本机私有凭证存储中，不写入 config.toml。"
        }

        (Lang::En, Key::SettingsSavedConfig) => "Saved to config.toml",
        (Lang::Zh, Key::SettingsSavedConfig) => "已同步 config.toml",

        (Lang::En, Key::SettingsSavedKey) => "Saved key to local store",
        (Lang::Zh, Key::SettingsSavedKey) => "密钥已保存至本机凭证存储",

        (Lang::En, Key::SettingsKeyCleared) => "Removed key from local store",
        (Lang::Zh, Key::SettingsKeyCleared) => "已移除本机密钥",

        (Lang::En, Key::SettingsKeySaveFailed) => "Unable to save key",
        (Lang::Zh, Key::SettingsKeySaveFailed) => "密钥保存失败",

        (Lang::En, Key::SettingsInvalidUrl) => "Invalid endpoint URL",
        (Lang::Zh, Key::SettingsInvalidUrl) => "接口地址无效",

        (Lang::En, Key::SettingsConfigSaveFailed) => "Unable to write config.toml",
        (Lang::Zh, Key::SettingsConfigSaveFailed) => "写入 config.toml 失败",

        (Lang::En, Key::SettingsTestAuthRequired) => "Check API key",
        (Lang::Zh, Key::SettingsTestAuthRequired) => "请检查 API 密钥",

        (Lang::En, Key::SettingsTestRateLimited) => "Rate limited",
        (Lang::Zh, Key::SettingsTestRateLimited) => "请求过于频繁",

        (Lang::En, Key::SettingsTestNetworkError) => "Connection failed",
        (Lang::Zh, Key::SettingsTestNetworkError) => "连接失败",

        (Lang::En, Key::SettingsTestTimeout) => "Connection timed out",
        (Lang::Zh, Key::SettingsTestTimeout) => "连接超时",

        (Lang::En, Key::SettingsTestInvalidConfig) => "Check endpoint settings",
        (Lang::Zh, Key::SettingsTestInvalidConfig) => "请检查接口配置",

        (Lang::En, Key::SettingsTestFailed) => "Test failed",
        (Lang::Zh, Key::SettingsTestFailed) => "测试失败",

        (Lang::En, Key::SettingsCliHint) => "Local command tool",
        (Lang::Zh, Key::SettingsCliHint) => "本机命令行工具",

        (Lang::En, Key::SettingsKeyPlaceholder) => "Enter API key…",
        (Lang::Zh, Key::SettingsKeyPlaceholder) => "输入 API 密钥…",

        (Lang::En, Key::SettingsUrlPlaceholder) => "https://api.example.com/v1",
        (Lang::Zh, Key::SettingsUrlPlaceholder) => "https://api.example.com/v1",

        (Lang::En, Key::SettingsOpenCustomFailed) => "Unable to open theme file",
        (Lang::Zh, Key::SettingsOpenCustomFailed) => "打开主题文件失败",

        (Lang::En, Key::TabUntitled) => "untitled",
        (Lang::Zh, Key::TabUntitled) => "未命名",

        (Lang::En, Key::StatusConfigIgnored) => "config.toml ignored",
        (Lang::Zh, Key::StatusConfigIgnored) => "config.toml 已忽略",

        (Lang::En, Key::StatusThemeWarning) => "Theme warning · check custom.toml",
        (Lang::Zh, Key::StatusThemeWarning) => "主题提示 · 请检查 custom.toml",

        (Lang::En, Key::StatusUpgradeFailed) => "Unable to open containing folder",
        (Lang::Zh, Key::StatusUpgradeFailed) => "打开所在文件夹失败",

        (Lang::En, Key::StatusOpenConfigFailed) => "Unable to open config.toml",
        (Lang::Zh, Key::StatusOpenConfigFailed) => "打开 config.toml 失败",

        (Lang::En, Key::StatusReloadFailed) => "File restored · reload open note failed",
        (Lang::Zh, Key::StatusReloadFailed) => "磁盘已恢复 · 笔记重新载入失败",

        (Lang::En, Key::SettingsCustomThemeDefaultPath) => "~/.config/hortus/themes/custom.toml",
        (Lang::Zh, Key::SettingsCustomThemeDefaultPath) => "~/.config/hortus/themes/custom.toml",

        (Lang::En, Key::SettingsConfigDirDefaultPath) => "~/.config/hortus/",
        (Lang::Zh, Key::SettingsConfigDirDefaultPath) => "~/.config/hortus/",

        (Lang::En, Key::AgentRoleUser) => "You",
        (Lang::Zh, Key::AgentRoleUser) => "用户",

        (Lang::En, Key::AgentRoleAssistant) => "Agent",
        (Lang::Zh, Key::AgentRoleAssistant) => "Agent",

        (Lang::En, Key::AgentEffortLabel) => "Effort",
        (Lang::Zh, Key::AgentEffortLabel) => "思考",

        (Lang::En, Key::AgentEffortDefault) => "Default",
        (Lang::Zh, Key::AgentEffortDefault) => "默认",

        (Lang::En, Key::AgentEffortLow) => "Low",
        (Lang::Zh, Key::AgentEffortLow) => "低",

        (Lang::En, Key::AgentEffortMedium) => "Medium",
        (Lang::Zh, Key::AgentEffortMedium) => "中",

        (Lang::En, Key::AgentEffortHigh) => "High",
        (Lang::Zh, Key::AgentEffortHigh) => "高",

        (Lang::En, Key::AgentEffortBuiltIn) => "Built-in",
        (Lang::Zh, Key::AgentEffortBuiltIn) => "工具内置",

        (Lang::En, Key::AgentPermAsk) => "Ask",
        (Lang::Zh, Key::AgentPermAsk) => "询问",

        (Lang::En, Key::AgentPermReadOnly) => "Read-only",
        (Lang::Zh, Key::AgentPermReadOnly) => "只读",

        (Lang::En, Key::AgentPermAuto) => "Auto",
        (Lang::Zh, Key::AgentPermAuto) => "自动",

        (Lang::En, Key::AgentPickerModelTitle) => "Select model",
        (Lang::Zh, Key::AgentPickerModelTitle) => "选择模型",

        (Lang::En, Key::AgentPickerEffortTitle) => "Thinking effort",
        (Lang::Zh, Key::AgentPickerEffortTitle) => "思考强度",

        (Lang::En, Key::AgentPickerRefreshModels) => "Refresh models",
        (Lang::Zh, Key::AgentPickerRefreshModels) => "刷新模型列表",

        (Lang::En, Key::AgentPickerRefreshing) => "Refreshing…",
        (Lang::Zh, Key::AgentPickerRefreshing) => "正在刷新…",

        (Lang::En, Key::AgentPickerRefreshed) => "Models updated",
        (Lang::Zh, Key::AgentPickerRefreshed) => "已刷新模型列表",

        (Lang::En, Key::AgentPickerCollapse) => "Hide",
        (Lang::Zh, Key::AgentPickerCollapse) => "收起",

        (Lang::En, Key::AgentModelKindLocal) => "Local",
        (Lang::Zh, Key::AgentModelKindLocal) => "本地端点",

        (Lang::En, Key::AgentModelKindAnthropic) => "Anthropic",
        (Lang::Zh, Key::AgentModelKindAnthropic) => "Anthropic",

        (Lang::En, Key::AgentModelKindOpenAi) => "OpenAI",
        (Lang::Zh, Key::AgentModelKindOpenAi) => "OpenAI 兼容",

        (Lang::En, Key::AgentModelKindAcp) => "ACP",
        (Lang::Zh, Key::AgentModelKindAcp) => "ACP",

        (Lang::En, Key::AgentModelKindCodex) => "Codex",
        (Lang::Zh, Key::AgentModelKindCodex) => "Codex",

        (Lang::En, Key::AgentModelKindCli) => "Command tool",
        (Lang::Zh, Key::AgentModelKindCli) => "命令行工具",

        (Lang::En, Key::AgentPromptPlaceholder) => "Ask or '/' commands…",
        (Lang::Zh, Key::AgentPromptPlaceholder) => "输入指令，「/」查看命令…",

        (Lang::En, Key::AgentSlashModelDesc) => "Switch model",
        (Lang::Zh, Key::AgentSlashModelDesc) => "切换模型",

        (Lang::En, Key::AgentSlashThinkDesc) => "Set thinking effort",
        (Lang::Zh, Key::AgentSlashThinkDesc) => "切换思考强度",

        (Lang::En, Key::AgentSlashModeDesc) => "Switch permission mode",
        (Lang::Zh, Key::AgentSlashModeDesc) => "切换会话权限",

        (Lang::En, Key::AgentSlashClearDesc) => "Clear conversation",
        (Lang::Zh, Key::AgentSlashClearDesc) => "清空当前对话",

        (Lang::En, Key::AgentSlashSettingsDesc) => "Open settings",
        (Lang::Zh, Key::AgentSlashSettingsDesc) => "打开设置",

        (Lang::En, Key::AgentApprovalAllowOnce) => "Allow once",
        (Lang::Zh, Key::AgentApprovalAllowOnce) => "允许一次",

        (Lang::En, Key::AgentApprovalAllowAlways) => "Always allow",
        (Lang::Zh, Key::AgentApprovalAllowAlways) => "始终允许",

        (Lang::En, Key::AgentApprovalDeny) => "Deny",
        (Lang::Zh, Key::AgentApprovalDeny) => "拒绝",

        (Lang::En, Key::AgentMissingApiKey) => "API key not configured for this endpoint.",
        (Lang::Zh, Key::AgentMissingApiKey) => "当前接口尚未配置 API 密钥。",

        (Lang::En, Key::AgentSnapshotRequired) => {
            "Folder snapshot unavailable. Session not started."
        }
        (Lang::Zh, Key::AgentSnapshotRequired) => "会话快照不可用，已阻止启动。",

        (Lang::En, Key::AgentTurnCancelled) => "Turn cancelled.",
        (Lang::Zh, Key::AgentTurnCancelled) => "已取消当前回合。",

        (Lang::En, Key::AgentErrAuthRequired) => {
            "Authentication failed. Check API key in Settings."
        }
        (Lang::Zh, Key::AgentErrAuthRequired) => "认证失败，请在设置中检查 API 密钥。",

        (Lang::En, Key::AgentErrRateLimited) => "Rate limited. Try again shortly.",
        (Lang::Zh, Key::AgentErrRateLimited) => "请求过于频繁，请稍后重试。",

        (Lang::En, Key::AgentErrNetwork) => "Network connection failed.",
        (Lang::Zh, Key::AgentErrNetwork) => "网络连接失败。",

        (Lang::En, Key::AgentErrTimeout) => "Request timed out.",
        (Lang::Zh, Key::AgentErrTimeout) => "请求超时。",

        (Lang::En, Key::AgentErrInvalidConfig) => "Invalid Agent configuration.",
        (Lang::Zh, Key::AgentErrInvalidConfig) => "Agent 配置无效。",

        (Lang::En, Key::AgentErrToolsUnsupported) => "Model does not support note tools.",
        (Lang::Zh, Key::AgentErrToolsUnsupported) => "当前模型不支持笔记工具。",

        (Lang::En, Key::AgentErrProtocol) => "Unexpected response from Agent.",
        (Lang::Zh, Key::AgentErrProtocol) => "Agent 响应格式异常。",

        (Lang::En, Key::AgentErrTurnBusy) => "Wait for the current turn to finish.",
        (Lang::Zh, Key::AgentErrTurnBusy) => "请等待当前回合完成。",

        (Lang::En, Key::AgentErrApprovalExpired) => "Approval request expired.",
        (Lang::Zh, Key::AgentErrApprovalExpired) => "审批请求已过期。",

        (Lang::En, Key::AgentErrClosed) => "Session closed.",
        (Lang::Zh, Key::AgentErrClosed) => "会话已关闭。",

        (Lang::En, Key::AgentErrStepLimit) => "Reached tool step limit.",
        (Lang::Zh, Key::AgentErrStepLimit) => "已达到单回合工具步数上限。",

        (Lang::En, Key::AgentErrSpawnFailed) => "Unable to start command tool.",
        (Lang::Zh, Key::AgentErrSpawnFailed) => "无法启动命令行工具。",

        (Lang::En, Key::AgentErrUnsupported) => "Capability unavailable for this tool.",
        (Lang::Zh, Key::AgentErrUnsupported) => "当前工具不支持该操作。",

        (Lang::En, Key::AgentErrRefreshFailed) => "Unable to refresh models.",
        (Lang::Zh, Key::AgentErrRefreshFailed) => "刷新模型列表失败。",

        (Lang::En, Key::AgentStatusDiskUpdatedDirty) => "File updated on disk · unsaved edits kept",
        (Lang::Zh, Key::AgentStatusDiskUpdatedDirty) => "磁盘已更新 · 已保留未保存内容",

        (Lang::En, Key::AgentStatusCleared) => "Conversation cleared",
        (Lang::Zh, Key::AgentStatusCleared) => "已清空对话",

        (Lang::En, Key::AgentStatusModelsCacheFailed) => "Unable to save model list",
        (Lang::Zh, Key::AgentStatusModelsCacheFailed) => "保存模型列表失败",
    }
}

pub fn format_agent_role(lang: Lang, model_short: &str) -> String {
    match lang {
        Lang::En | Lang::Zh => format!("Agent · {model_short}"),
    }
}

pub fn format_thought_header(lang: Lang, open: bool, effort_label: &str, secs: f32) -> String {
    let tri = if open { "▾" } else { "▸" };
    match lang {
        Lang::En => format!("{tri} Thinking · {effort_label} · {secs:.1}s"),
        Lang::Zh => format!("{tri} 思考 · {effort_label} · {secs:.1} 秒"),
    }
}

pub fn format_model_switched(lang: Lang, model_full: &str) -> String {
    match lang {
        Lang::En => format!("Switched model to {model_full}"),
        Lang::Zh => format!("模型已切换为 {model_full}"),
    }
}

pub fn format_effort_switched(lang: Lang, effort_label: &str) -> String {
    match lang {
        Lang::En => format!("Thinking effort set to {effort_label}"),
        Lang::Zh => format!("思考强度已设为「{effort_label}」"),
    }
}

pub fn format_perm_switched(lang: Lang, perm_label: &str) -> String {
    match lang {
        Lang::En => format!("Permission mode set to {perm_label}"),
        Lang::Zh => format!("权限已切换为「{perm_label}」"),
    }
}

pub fn format_models_ok(lang: Lang, count: usize) -> String {
    match lang {
        Lang::En if count == 0 => "Connected · endpoint reachable".into(),
        Lang::Zh if count == 0 => "连接正常 · 接口可达".into(),
        Lang::En => format!("Connected · {count} models"),
        Lang::Zh => format!("连接正常 · {count} 个模型"),
    }
}

pub fn format_test_error(lang: Lang, err: hortus_agent::api::ApiError) -> &'static str {
    use hortus_agent::api::ApiError;
    match err {
        ApiError::AuthRequired => tr(lang, Key::SettingsTestAuthRequired),
        ApiError::RateLimited => tr(lang, Key::SettingsTestRateLimited),
        ApiError::NetworkError => tr(lang, Key::SettingsTestNetworkError),
        ApiError::Timeout => tr(lang, Key::SettingsTestTimeout),
        ApiError::InvalidConfig => tr(lang, Key::SettingsTestInvalidConfig),
        _ => tr(lang, Key::SettingsTestFailed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::path::Path;

    const ALL_KEYS: &[Key] = &[
        Key::ModeRead,
        Key::ModeEdit,
        Key::ModeSource,
        Key::EncodingUtf8,
        Key::DrawerCloseHint,
        Key::DrawerHeaderDiagram,
        Key::DrawerHeaderMath,
        Key::DrawerHeaderFrontmatter,
        Key::DiagramErrorPrefix,
        Key::MathErrorPrefix,
        Key::StatusSaved,
        Key::StatusSaveFailed,
        Key::StatusConflict,
        Key::StatusMissing,
        Key::StatusModified,
        Key::StatusSwitchedFile,
        Key::StatusSettings,
        Key::StatusCloseDirtyPrompt,
        Key::StatusReloadedConfig,
        Key::StatusReloadedTheme,
        Key::StatusUpgradedFolder,
        Key::StatusLinkBroken,
        Key::StatusLinkAmbiguous,
        Key::StatusRestoredFile,
        Key::StatusRestoreFailed,
        Key::StatusSnapshotUnavailable,
        Key::StatusHistorySkippedVault,
        Key::StatusJumpedHeading,
        Key::EmptyFolder,
        Key::FileSwitcherTitle,
        Key::FileSwitcherEmpty,
        Key::FileSwitcherHint,
        Key::UnsupportedDiagram,
        Key::LeftTabFiles,
        Key::LeftTabSearch,
        Key::LeftTabTags,
        Key::SearchPlaceholder,
        Key::SearchEmpty,
        Key::TagsEmpty,
        Key::FilesEmpty,
        Key::TagFilterClear,
        Key::RightTabOutline,
        Key::RightTabBacklinks,
        Key::RightTabChanges,
        Key::RightTabAgent,
        Key::OutlineEmpty,
        Key::BacklinksEmpty,
        Key::ChangesEmpty,
        Key::ChangesRestoreAction,
        Key::ChangesUnavailable,
        Key::AgentReadyTitle,
        Key::AgentReadyNote,
        Key::AgentNoProfile,
        Key::AgentOpenSettingsAction,
        Key::TabQuickOpenAction,
        Key::StandaloneBannerLabel,
        Key::StandaloneOpenFolderAction,
        Key::QuickOpenTitle,
        Key::QuickOpenPlaceholder,
        Key::QuickOpenEmpty,
        Key::QuickOpenCmdSettings,
        Key::QuickOpenCmdSettingsHint,
        Key::QuickOpenCmdConfig,
        Key::QuickOpenCmdConfigHint,
        Key::CloseEscAction,
        Key::DoneEscAction,
        Key::DiagramViewerTitle,
        Key::DiagramViewerZoomOut,
        Key::DiagramViewerZoomIn,
        Key::DiagramViewerHint,
        Key::SettingsTitle,
        Key::SettingsTabAppearance,
        Key::SettingsTabEditor,
        Key::SettingsTabAgent,
        Key::SettingsOpenConfigToml,
        Key::SettingsLabelTheme,
        Key::SettingsLabelColorMode,
        Key::SettingsModeDark,
        Key::SettingsModeLight,
        Key::SettingsThemeAnsi,
        Key::SettingsLabelCustomTheme,
        Key::SettingsCustomizeAction,
        Key::SettingsFootAppearance,
        Key::SettingsLabelDefaultView,
        Key::SettingsLabelGraphics,
        Key::SettingsGraphicsImage,
        Key::SettingsGraphicsAscii,
        Key::SettingsLabelHeadingScale,
        Key::SettingsHeadingScaled,
        Key::SettingsHeadingUniform,
        Key::SettingsLabelConfigDir,
        Key::SettingsFootEditor,
        Key::SettingsLabelProfile,
        Key::SettingsProfileAnthropic,
        Key::SettingsProfileOpenAi,
        Key::SettingsLabelBaseUrl,
        Key::SettingsLabelApiKey,
        Key::SettingsLabelCommand,
        Key::SettingsShowKeyAction,
        Key::SettingsHideKeyAction,
        Key::SettingsTestConnectionAction,
        Key::SettingsLabelMcp,
        Key::SettingsMcpReadOnly,
        Key::SettingsCopyMcpAction,
        Key::SettingsMcpCopied,
        Key::SettingsFootAgent,
        Key::SettingsSavedConfig,
        Key::SettingsSavedKey,
        Key::SettingsKeyCleared,
        Key::SettingsKeySaveFailed,
        Key::SettingsInvalidUrl,
        Key::SettingsConfigSaveFailed,
        Key::SettingsTestAuthRequired,
        Key::SettingsTestRateLimited,
        Key::SettingsTestNetworkError,
        Key::SettingsTestTimeout,
        Key::SettingsTestInvalidConfig,
        Key::SettingsTestFailed,
        Key::SettingsCliHint,
        Key::SettingsKeyPlaceholder,
        Key::SettingsUrlPlaceholder,
        Key::SettingsOpenCustomFailed,
        Key::TabUntitled,
        Key::StatusConfigIgnored,
        Key::StatusThemeWarning,
        Key::StatusUpgradeFailed,
        Key::StatusOpenConfigFailed,
        Key::StatusReloadFailed,
        Key::SettingsCustomThemeDefaultPath,
        Key::SettingsConfigDirDefaultPath,
        Key::AgentRoleUser,
        Key::AgentRoleAssistant,
        Key::AgentEffortLabel,
        Key::AgentEffortDefault,
        Key::AgentEffortLow,
        Key::AgentEffortMedium,
        Key::AgentEffortHigh,
        Key::AgentEffortBuiltIn,
        Key::AgentPermAsk,
        Key::AgentPermReadOnly,
        Key::AgentPermAuto,
        Key::AgentPickerModelTitle,
        Key::AgentPickerEffortTitle,
        Key::AgentPickerRefreshModels,
        Key::AgentPickerRefreshing,
        Key::AgentPickerRefreshed,
        Key::AgentPickerCollapse,
        Key::AgentModelKindLocal,
        Key::AgentModelKindAnthropic,
        Key::AgentModelKindOpenAi,
        Key::AgentModelKindAcp,
        Key::AgentModelKindCodex,
        Key::AgentModelKindCli,
        Key::AgentPromptPlaceholder,
        Key::AgentSlashModelDesc,
        Key::AgentSlashThinkDesc,
        Key::AgentSlashModeDesc,
        Key::AgentSlashClearDesc,
        Key::AgentSlashSettingsDesc,
        Key::AgentApprovalAllowOnce,
        Key::AgentApprovalAllowAlways,
        Key::AgentApprovalDeny,
        Key::AgentMissingApiKey,
        Key::AgentSnapshotRequired,
        Key::AgentTurnCancelled,
        Key::AgentErrAuthRequired,
        Key::AgentErrRateLimited,
        Key::AgentErrNetwork,
        Key::AgentErrTimeout,
        Key::AgentErrInvalidConfig,
        Key::AgentErrToolsUnsupported,
        Key::AgentErrProtocol,
        Key::AgentErrTurnBusy,
        Key::AgentErrApprovalExpired,
        Key::AgentErrClosed,
        Key::AgentErrStepLimit,
        Key::AgentErrSpawnFailed,
        Key::AgentErrUnsupported,
        Key::AgentErrRefreshFailed,
        Key::AgentStatusDiskUpdatedDirty,
        Key::AgentStatusCleared,
        Key::AgentStatusModelsCacheFailed,
    ];

    fn is_cjk(ch: char) -> bool {
        ('\u{4E00}'..='\u{9FFF}').contains(&ch)
    }

    fn strip_cfg_test(text: &str) -> String {
        let mut out = String::new();
        let bytes = text.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if text[i..].starts_with("#[cfg(test)]") {
                let mut j = i + "#[cfg(test)]".len();
                while j < bytes.len() && bytes[j] != b'{' && bytes[j] != b';' {
                    j += 1;
                }
                if j < bytes.len() && bytes[j] == b';' {
                    i = j + 1;
                    continue;
                }
                if j < bytes.len() && bytes[j] == b'{' {
                    let mut depth = 1usize;
                    j += 1;
                    while j < bytes.len() && depth > 0 {
                        if bytes[j] == b'{' {
                            depth += 1;
                        } else if bytes[j] == b'}' {
                            depth -= 1;
                        }
                        j += 1;
                    }
                    i = j;
                    continue;
                }
            }
            let ch = text[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
        out
    }

    #[test]
    fn copy_matches_glossary_rules() {
        let glossary_path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/copy-glossary.json");
        let glossary: Value =
            serde_json::from_str(&std::fs::read_to_string(glossary_path).unwrap()).unwrap();

        let mut forbidden_zh: Vec<&str> =
            vec!["实时预览", "U+10EEEE", "OSC 66", "……", "...", "“", "”"];
        let mut forbidden_en: Vec<&str> =
            vec!["实时预览", "U+10EEEE", "OSC 66", "……", "...", "KiB", "MiB"];

        for key in ["forbidden", "ui_forbidden_zh"] {
            if let Some(arr) = glossary[key].as_array() {
                forbidden_zh.extend(arr.iter().filter_map(Value::as_str));
            }
        }
        if let Some(map) = glossary["preferred"].as_object() {
            for arr in map.values().filter_map(Value::as_array) {
                forbidden_zh.extend(arr.iter().filter_map(Value::as_str));
            }
        }
        if let Some(map) = glossary["ui_preferred_zh"].as_object() {
            for arr in map.values().filter_map(Value::as_array) {
                forbidden_zh.extend(arr.iter().filter_map(Value::as_str));
            }
        }
        if let Some(arr) = glossary["ui_forbidden_en"].as_array() {
            forbidden_en.extend(arr.iter().filter_map(Value::as_str));
        }
        if let Some(arr) = glossary["diagnostic_terms"].as_array() {
            forbidden_zh.extend(arr.iter().filter_map(Value::as_str));
        }
        if let Some(arr) = glossary["forbidden_directions"].as_array() {
            forbidden_zh.extend(arr.iter().filter_map(Value::as_str));
        }
        let sp_patterns: Vec<&str> = glossary["single_point_label_patterns"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();

        for &key in ALL_KEYS {
            let key_name = format!("{key:?}");
            let is_short_label = key_name.contains("Tab")
                || key_name.contains("Title")
                || key_name.contains("Label")
                || key_name.contains("Action")
                || key_name.contains("Mode");

            let en = tr(Lang::En, key);
            let zh = tr(Lang::Zh, key);
            assert!(!en.trim().is_empty(), "empty EN for {key:?}");
            assert!(!zh.trim().is_empty(), "empty ZH for {key:?}");

            for word in &forbidden_zh {
                assert!(
                    !zh.contains(word),
                    "ZH {key:?} contains forbidden {word:?}: {zh:?}"
                );
            }
            for word in &forbidden_en {
                assert!(
                    !en.contains(word),
                    "EN {key:?} contains forbidden {word:?}: {en:?}"
                );
            }

            if is_short_label || (zh.chars().count() <= 16 && !zh.contains('。')) {
                for pat in &sp_patterns {
                    if key == Key::DiagramViewerHint && *pat == " / " {
                        continue;
                    }
                    assert!(
                        !zh.contains(pat),
                        "short ZH label {key:?} contains conjunction {pat:?}: {zh:?}"
                    );
                }
            }
            if is_short_label && (en.len() <= 34) {
                for pat in [" / ", " & "] {
                    if key == Key::DiagramViewerHint && pat == " / " {
                        continue;
                    }
                    assert!(
                        !en.contains(pat),
                        "short EN label {key:?} contains conjunction {pat:?}: {en:?}"
                    );
                }
            }

            // Half-width space between CJK and ASCII letters/digits (ignoring file names like config.toml).
            let zh_chars: Vec<char> = zh.chars().collect();
            for pair in zh_chars.windows(2) {
                let (a, b) = (pair[0], pair[1]);
                let missing = (is_cjk(a) && b.is_ascii_alphanumeric())
                    || (a.is_ascii_alphanumeric() && is_cjk(b));
                assert!(!missing, "missing CJK/ASCII space in ZH {key:?}: {zh:?}");
            }
        }
        assert_eq!(tr(Lang::Zh, Key::ModeRead), "阅读");
        assert_eq!(tr(Lang::Zh, Key::ModeEdit), "编辑");
        assert_eq!(tr(Lang::Zh, Key::ModeSource), "源码");
    }

    #[test]
    fn no_hardcoded_chinese_outside_i18n() {
        let src_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        for entry in std::fs::read_dir(src_dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().and_then(|s| s.to_str()) != Some("rs") {
                continue;
            }
            if path.file_name().and_then(|s| s.to_str()) == Some("i18n.rs") {
                continue;
            }
            let raw = std::fs::read_to_string(&path).unwrap();
            let stripped = strip_cfg_test(&raw);
            for (lineno, line) in stripped.lines().enumerate() {
                let code = line.split("//").next().unwrap_or("");
                let mut in_str = false;
                let mut escaped = false;
                let mut buf = String::new();
                for ch in code.chars() {
                    if in_str {
                        if escaped {
                            buf.push(ch);
                            escaped = false;
                        } else if ch == '\\' {
                            escaped = true;
                        } else if ch == '"' {
                            assert!(
                                !buf.chars().any(is_cjk),
                                "hardcoded Chinese in {}:{}: {:?}",
                                path.display(),
                                lineno + 1,
                                buf
                            );
                            buf.clear();
                            in_str = false;
                        } else {
                            buf.push(ch);
                        }
                    } else if ch == '"' {
                        in_str = true;
                    }
                }
            }
        }
    }
}
