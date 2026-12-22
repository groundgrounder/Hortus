import AppKit
import HortusCore
import SwiftUI

/// 保存设置并按结果决定是否关闭窗口的协调动作（校验失败或磁盘冲突时保持窗口打开）。
@MainActor
enum SettingsSaveAction {
    @discardableResult
    static func saveAndCloseIfSucceeded(
        model: SettingsModel,
        force: Bool = false,
        close: () -> Void
    ) async -> Bool {
        let succeeded = await model.save(force: force)
        guard succeeded, !model.conflict, !model.statusIsError else {
            return false
        }
        close()
        return true
    }
}

/// 捕获设置窗口引用并挂接设置窗专用 `ToolbarFocusGuard`，根治打开设置或切页时默认按钮蓝框。
private struct SettingsWindowAccessor: NSViewRepresentable {
    let tab: SettingsModel.Tab
    let onAttach: (NSWindow, ToolbarFocusGuard) -> Void

    func makeCoordinator() -> Coordinator {
        Coordinator(onAttach: onAttach)
    }

    func makeNSView(context: Context) -> BridgeView {
        let view = BridgeView()
        view.onWindowChange = { [weak coordinator = context.coordinator] window in
            coordinator?.attachIfNeeded(window: window)
        }
        return view
    }

    func updateNSView(_ nsView: BridgeView, context: Context) {
        context.coordinator.onAttach = onAttach
        context.coordinator.attachIfNeeded(window: nsView.window)
        if context.coordinator.lastTab != tab {
            context.coordinator.lastTab = tab
            context.coordinator.focusGuard?.sweepIfNeeded()
        }
    }

    final class BridgeView: NSView {
        var onWindowChange: ((NSWindow?) -> Void)?

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            onWindowChange?(window)
        }
    }

    @MainActor
    final class Coordinator {
        var onAttach: (NSWindow, ToolbarFocusGuard) -> Void
        weak var window: NSWindow?
        var focusGuard: ToolbarFocusGuard?
        var lastTab: SettingsModel.Tab?

        init(onAttach: @escaping (NSWindow, ToolbarFocusGuard) -> Void) {
            self.onAttach = onAttach
        }

        func attachIfNeeded(window: NSWindow?) {
            guard let window else { return }
            if self.window !== window || focusGuard == nil {
                self.window = window
                let guardObj = ToolbarFocusGuard(window: window, mode: .settings)
                self.focusGuard = guardObj
                onAttach(window, guardObj)
            }
        }
    }
}

/// 原生分组表单与 Master-Detail Agent 设置页；所有文案来自 String Catalog，源语言英文。
struct SettingsView: View {
    @Environment(\.dismiss) private var dismiss
    @State private var model: SettingsModel
    @State private var hostingWindow: NSWindow?
    @State private var focusGuard: ToolbarFocusGuard?
    var onClose: (() -> Void)?

    init(application: ApplicationWorkspace, onClose: (() -> Void)? = nil) {
        _model = State(initialValue: SettingsModel(application: application))
        self.onClose = onClose
    }

    var body: some View {
        @Bindable var model = model
        VStack(spacing: 0) {
            TabView(selection: $model.tab) {
                GeneralSettingsView(model: model)
                    .tabItem { Label(L10n.string("General"), systemImage: "gearshape") }
                    .tag(SettingsModel.Tab.general)
                TerminalSettingsView(model: model)
                    .tabItem { Label(L10n.string("Terminal"), systemImage: "terminal") }
                    .tag(SettingsModel.Tab.terminal)
                AgentSettingsView(model: model)
                    .tabItem { Label(L10n.string("Agent"), systemImage: "sparkles") }
                    .tag(SettingsModel.Tab.agent)
                ConfigurationSettingsView(model: model)
                    .tabItem { Label(L10n.string("Configuration"), systemImage: "doc.text") }
                    .tag(SettingsModel.Tab.configuration)
            }
            .disabled(model.saving)
            Divider()
            footer
        }
        .frame(width: 680, height: 600)
        .background(
            SettingsWindowAccessor(tab: model.tab) { window, guardObj in
                hostingWindow = window
                focusGuard = guardObj
            }
        )
        .onAppear {
            if let preferred = model.application.preferredSettingsTab {
                model.tab = preferred
                model.application.preferredSettingsTab = nil
            }
            focusGuard?.sweepIfNeeded()
            #if DEBUG
            SettingsInspectionBridge.current = model
            #endif
        }
        .onChange(of: model.application.preferredSettingsTab) { _, preferred in
            guard let preferred else { return }
            model.tab = preferred
            model.application.preferredSettingsTab = nil
        }
        .task {
            #if DEBUG
            if let path = SettingsInspectionBridge.loginPathOverride {
                model.loginPathOverride = path
            }
            #endif
            await model.loadFonts()
            let deadline = ProcessInfo.processInfo.systemUptime + 10
            while model.application.core == nil, ProcessInfo.processInfo.systemUptime < deadline {
                try? await Task.sleep(for: .milliseconds(50))
            }
            await model.load()
            focusGuard?.sweepIfNeeded()
        }
        .alert(L10n.string("config.toml was changed on disk"), isPresented: $model.conflict) {
            Button(L10n.string("Reload from Disk")) { Task { await model.load() } }
            Button(L10n.string("Overwrite")) {
                Task { await saveAndCloseIfSucceeded(force: true) }
            }
            Button(L10n.string("Cancel"), role: .cancel) { model.conflict = false }
        } message: {
            Text(L10n.string("Your edits were not written. Reload the current file, or overwrite it deliberately."))
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(L10n.string("Settings"))
    }

    private func saveAndCloseIfSucceeded(force: Bool) async {
        _ = await SettingsSaveAction.saveAndCloseIfSucceeded(model: model, force: force) {
            closeSettingsWindow()
        }
    }

    private func closeSettingsWindow() {
        if let onClose {
            onClose()
        } else if let hostingWindow {
            hostingWindow.performClose(nil)
        } else {
            dismiss()
        }
    }

    private var footer: some View {
        HStack(spacing: 10) {
            if model.loading {
                ProgressView().controlSize(.small)
                Text(L10n.string("Loading settings…")).foregroundStyle(.secondary)
            } else if let message = model.statusMessage {
                Label(message, systemImage: model.statusIsError ? "exclamationmark.triangle" : "checkmark.circle")
                    .foregroundStyle(model.statusIsError ? Color.red : Color.secondary)
                    .lineLimit(2)
            }
            Spacer()
            Button(L10n.string("Cancel")) {
                model.cancelAgentConnectionTest()
                closeSettingsWindow()
            }
            .keyboardShortcut(.cancelAction)
            .disabled(model.saving)

            Button(L10n.string("Save")) {
                Task { await saveAndCloseIfSucceeded(force: false) }
            }
            .buttonStyle(.borderedProminent)
            .keyboardShortcut(.defaultAction)
            .disabled(!model.canSave)
            .accessibilityLabel(L10n.string("Save settings"))
        }
        .padding(12)
    }
}

private struct GeneralSettingsView: View {
    @Bindable var model: SettingsModel

    private var previewSize: CGFloat {
        CGFloat(min(max(model.fontSize.isFinite ? model.fontSize : 15, 12), 18))
    }

    private var bodyPopoverBinding: Binding<Bool>? {
        #if DEBUG
        $model.inspectionBodyFontPopoverPresented
        #else
        nil
        #endif
    }

    private var codePopoverBinding: Binding<Bool>? {
        #if DEBUG
        $model.inspectionCodeFontPopoverPresented
        #else
        nil
        #endif
    }

    var body: some View {
        Form {
            Section(L10n.string("Text")) {
                LabeledContent(L10n.string("Body font size")) {
                    HStack(spacing: 8) {
                        TextField("", value: $model.fontSize, format: .number, prompt: Text("15"))
                            .multilineTextAlignment(.trailing)
                            .frame(width: 90)
                            .accessibilityLabel(L10n.string("Body font size"))
                        Stepper("", value: $model.fontSize, in: 9...40, step: 1)
                            .labelsHidden()
                            .accessibilityLabel(L10n.string("Adjust body font size"))
                        Text(L10n.string("pt")).foregroundStyle(.secondary)
                    }
                }
                if !model.fontSizeIsValid {
                    Label(L10n.string("Font size must be between 9 and 40 points"),
                          systemImage: "exclamationmark.triangle")
                        .foregroundStyle(.red)
                        .accessibilityLabel(L10n.string("Font size must be between 9 and 40 points"))
                }
                Picker(L10n.string("Default view"), selection: $model.defaultView) {
                    Text(L10n.string("Reading")).tag("reading")
                    Text(L10n.string("Editing")).tag("editing")
                }
                .pickerStyle(.segmented)
                .accessibilityLabel(L10n.string("Default view"))

                VStack(alignment: .leading, spacing: 8) {
                    FontFamilyPicker(
                        label: L10n.string("Body font"),
                        selection: $model.bodyFont,
                        families: model.bodyFontFamilies,
                        localizedNames: model.localizedFontNames,
                        defaultLabel: L10n.string("System Default (SF Pro)"),
                        availability: model.bodyFontAvailability,
                        loading: model.fontsLoading,
                        accessibilityIdentifier: "settings-body-font-picker",
                        externalPresented: bodyPopoverBinding
                    )
                    FontSamplePreview(
                        text: L10n.string("The quick brown fox jumps over the lazy dog 0123456789"),
                        font: AppFonts.bodySwiftUIFont(family: model.bodyFont, size: previewSize)
                    )
                    if model.bodyFontAvailability == .notInstalled {
                        Label(L10n.string("This font is not installed; body text falls back to SF Pro."),
                              systemImage: "exclamationmark.triangle")
                            .font(.callout)
                            .foregroundStyle(.orange)
                    }
                }

                VStack(alignment: .leading, spacing: 8) {
                    FontFamilyPicker(
                        label: L10n.string("Code font"),
                        selection: $model.codeFont,
                        families: model.fontFamilies,
                        localizedNames: model.localizedFontNames,
                        defaultLabel: L10n.string("System Default (SF Mono)"),
                        availability: model.codeFontAvailability,
                        loading: model.fontsLoading,
                        accessibilityIdentifier: "settings-code-font-picker",
                        externalPresented: codePopoverBinding
                    )
                    FontSamplePreview(
                        text: L10n.string("let count = 0123456789; // il1I O0 {} [] =>"),
                        font: AppFonts.codeSwiftUIFont(family: model.codeFont, size: max(12, previewSize - 1))
                    )
                    if model.codeFontAvailability == .notInstalled {
                        Label(L10n.string("This font is not installed; code falls back to SF Mono."),
                              systemImage: "exclamationmark.triangle")
                            .font(.callout)
                            .foregroundStyle(.orange)
                    } else if model.codeFontAvailability == .notMonospaced {
                        Label(L10n.string("This font is not monospaced; code falls back to SF Mono."),
                              systemImage: "exclamationmark.triangle")
                            .font(.callout)
                            .foregroundStyle(.orange)
                    }
                }
            }
            Section(L10n.string("Toolbar")) {
                Toggle(L10n.string("Show toolbar text labels"), isOn: $model.showToolbarLabels)
                    .accessibilityIdentifier("settings-show-toolbar-labels")
            }
            Section(L10n.string("External Editor")) {
                Picker(L10n.string("Editor"), selection: Binding(
                    get: { model.externalEditorPreset },
                    set: { model.selectExternalEditorPreset($0) }
                )) {
                    Text(L10n.string("System Default")).tag("system")
                    Divider()
                    ForEach(model.externalEditorPresets, id: \.id) { preset in
                        Text(verbatim: preset.displayName).tag(preset.id)
                    }
                    Divider()
                    Text(L10n.string("Custom…")).tag("custom")
                }
                .accessibilityIdentifier("settings-external-editor-picker")

                if model.externalEditorPreset == "system" {
                    Text(L10n.string("Using system default for unsupported code files"))
                        .font(.callout)
                        .foregroundStyle(.secondary)
                } else {
                    LabeledContent(L10n.string("Command")) {
                        HStack(spacing: 8) {
                            TextField("", text: Binding(
                                get: { model.externalEditorCommand },
                                set: {
                                    model.externalEditorCommand = $0
                                    model.externalEditorValidationError = nil
                                    model.scheduleExternalEditorProbe()
                                }
                            ), prompt: Text(verbatim: "code"))
                            .font(.system(.body, design: .monospaced))
                            .accessibilityIdentifier("settings-external-editor-command")
                            Button(L10n.string("Choose…")) {
                                model.chooseExternalEditorCommand()
                            }
                        }
                    }

                    VStack(alignment: .leading, spacing: 4) {
                        LabeledContent(L10n.string("Arguments")) {
                            TextField("", text: Binding(
                                get: { model.externalEditorArgsText },
                                set: { model.updateExternalEditorArgsFromText($0) }
                            ), prompt: Text(verbatim: "--goto {file}:{line}:{col}"))
                            .font(.system(.body, design: .monospaced))
                            .accessibilityIdentifier("settings-external-editor-args")
                        }
                        Text(L10n.string("Supports {file}, {line}, {end_line}, and {col} placeholders."))
                            .font(.caption)
                            .foregroundStyle(.secondary)
                    }

                    if let validationError = model.externalEditorValidationError {
                        Label(validationError, systemImage: "exclamationmark.triangle")
                            .font(.callout)
                            .foregroundStyle(.red)
                    } else if let probe = model.externalEditorProbe, probe.configured {
                        if probe.available, let executable = probe.executable {
                            Label(L10n.string("Available: %@", executable), systemImage: "checkmark.circle")
                                .font(.callout)
                                .foregroundStyle(.secondary)
                                .lineLimit(1)
                                .truncationMode(.middle)
                                .accessibilityIdentifier("settings-external-editor-probe-ok")
                        } else if let errorKey = probe.error {
                            Label(L10n.macErrorKey(errorKey), systemImage: "exclamationmark.triangle")
                                .font(.callout)
                                .foregroundStyle(.orange)
                                .accessibilityIdentifier("settings-external-editor-probe-warn")
                        }
                    }
                }
            }
        }
        .formStyle(.grouped)
    }
}

private struct TerminalSettingsView: View {
    @Bindable var model: SettingsModel

    private var previewSize: CGFloat {
        CGFloat(min(max(model.fontSize.isFinite ? model.fontSize : 15, 12), 18))
    }

    var body: some View {
        Form {
            Section(L10n.string("Terminal Font")) {
                if model.fontsLoading {
                    HStack(spacing: 8) {
                        ProgressView().controlSize(.small)
                        Text(L10n.string("Reading installed fonts…")).foregroundStyle(.secondary)
                    }
                }
                VStack(alignment: .leading, spacing: 8) {
                    FontFamilyPicker(
                        label: L10n.string("Monospaced font"),
                        selection: $model.terminalFont,
                        families: model.fontFamilies,
                        localizedNames: model.localizedFontNames,
                        defaultLabel: L10n.string("System Default (SF Mono)"),
                        availability: model.terminalFontAvailability,
                        loading: model.fontsLoading,
                        accessibilityIdentifier: "settings-terminal-font-picker"
                    )
                    FontSamplePreview(
                        text: L10n.string("let count = 0123456789; // il1I O0 {} [] =>"),
                        font: AppFonts.codeSwiftUIFont(family: model.terminalFont, size: max(12, previewSize - 1))
                    )
                    if model.terminalFontAvailability == .notInstalled {
                        Label(L10n.string("This font is not installed; the terminal falls back to SF Mono."),
                              systemImage: "exclamationmark.triangle")
                            .font(.callout)
                            .foregroundStyle(.orange)
                    } else if model.terminalFontAvailability == .notMonospaced {
                        Label(L10n.string("This font is not monospaced; the terminal falls back to SF Mono."),
                              systemImage: "exclamationmark.triangle")
                            .font(.callout)
                            .foregroundStyle(.orange)
                    }
                }
            }
        }
        .formStyle(.grouped)
    }
}

/// 1:1 对齐定稿样张方案 A 的「设置 → Agent」：
/// - 顶部 100% 全宽页签栏连续无穿透，四周 16 pt 外边距与 16 pt 栏间距；
/// - 左侧 204 pt 内嵌圆角细边卡片（与右侧表单同源）：上段「已配置」+ 中段未添加「本机已安装」（自动显隐）+ 嵌底 `+ / − / ↻`；
/// - 右侧详情区顶边与左侧圆角卡片齐平：配置档标题 + 默认态 + 5 行干净分组卡 + 折叠环境变量卡。
private struct AgentSettingsView: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast
    @Bindable var model: SettingsModel
    @State private var envExpanded = false
    @State private var addMenuHovered = false
    @State private var keyVisible = false
    @State private var revealedStoredKey = ""
    @State private var keyRevealTask: Task<Void, Never>?
    @State private var advancedExpanded = false
    @State private var modelListVisible = false
    @State private var modelPopoverTask: Task<Void, Never>?

    private var dark: Bool { colorScheme == .dark }
    private var increasedContrast: Bool { contrast == .increased }
    private var hairline: CGFloat { ChromeMetrics.hairlineBorderWidth(increasedContrast: increasedContrast) }

    private var adapterBinding: Binding<String> {
        Binding(
            get: { model.selectedProtocol },
            set: { model.setAgentAdapter($0) }
        )
    }

    private var argsTextBinding: Binding<String> {
        Binding(
            get: { model.agentArgsText },
            set: { model.updateAgentArgsFromText($0) }
        )
    }

    private var cardBackground: Color {
        if dark {
            return Color.white.opacity(increasedContrast ? 0.08 : 0.055)
        }
        return Color(nsColor: .controlBackgroundColor)
    }

    private var cardBorder: Color {
        if dark {
            return Color.white.opacity(increasedContrast ? 0.24 : 0.09)
        }
        return Color.black.opacity(increasedContrast ? 0.24 : 0.08)
    }

    var body: some View {
        HStack(alignment: .top, spacing: 16) {
            masterSidebar
                .frame(width: 204)
                .frame(maxHeight: .infinity)
            detailPane
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .padding(16)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .onChange(of: model.agentCommand) {
            model.syncCurrentProfileFromFields()
            model.scheduleProbe()
        }
        .onChange(of: model.agentProxyMode) {
            model.syncCurrentProfileFromFields()
        }
        .onChange(of: model.agentProxyURL) {
            model.syncCurrentProfileFromFields()
        }
        .onChange(of: model.agentEnvText) {
            model.syncCurrentProfileFromFields()
        }
        .onChange(of: model.agentEnvUnsetText) {
            model.syncCurrentProfileFromFields()
        }
        .onChange(of: model.envValidationError) { _, newValue in
            if newValue != nil {
                envExpanded = true
            }
        }
        .onChange(of: model.selectedProfileID) {
            hideKey()
            modelPopoverTask?.cancel()
            modelPopoverTask = nil
            modelListVisible = false
            advancedExpanded = false
        }
        .onChange(of: model.selectedProtocol) { hideKey() }
        .onChange(of: model.api.models) { _, models in
            modelPopoverTask?.cancel()
            modelPopoverTask = nil
            guard let models, !models.isEmpty else {
                modelListVisible = false
                return
            }
            modelPopoverTask = Task { @MainActor in
                await Task.yield()
                guard !Task.isCancelled,
                      model.api.request == nil,
                      model.api.models?.isEmpty == false else { return }
                modelListVisible = true
            }
        }
        .onChange(of: model.api.validation) {
            if model.api.validation != nil && model.api.validationIsAdvanced {
                advancedExpanded = true
            }
        }
        .onDisappear {
            modelPopoverTask?.cancel()
            modelPopoverTask = nil
            modelListVisible = false
            hideKey()
            model.cancelAgentConnectionTest()
        }
        #if DEBUG
        .onAppear { advancedExpanded = model.inspectionApiAdvancedExpanded }
        .onChange(of: model.inspectionApiAdvancedExpanded) { advancedExpanded = model.inspectionApiAdvancedExpanded }
        #endif
    }

    // MARK: - Left Inset Master Card (204 pt, Plan A)

    private var masterSidebar: some View {
        let cardShape = RoundedRectangle(cornerRadius: 11, style: .continuous)
        return VStack(spacing: 0) {
            ScrollView(.vertical) {
                VStack(alignment: .leading, spacing: 2) {
                    sectionHeader(L10n.string("Configured"))
                    if model.profileIDs.isEmpty {
                        Text(L10n.string("None"))
                            .font(.caption)
                            .foregroundStyle(.tertiary)
                            .padding(.horizontal, 10)
                            .padding(.vertical, 6)
                    } else {
                        ForEach(model.agentProfiles) { profile in
                            let command = profile.command.trimmingCharacters(in: .whitespacesAndNewlines)
                            masterProfileRow(id: profile.id, name: profile.name, subtitle: command.isEmpty ? ""
                                : URL(fileURLWithPath: command).lastPathComponent)
                        }
                        ForEach(model.api.profiles) { profile in
                            let info = profile.info
                            let host = URLComponents(string: info.baseUrl)?.host
                            masterProfileRow(id: info.id, name: info.name,
                                subtitle: info.model.isEmpty ? (host ?? info.format.displayName) : info.model)
                        }
                    }

                    if !model.unaddedDetectedAgents.isEmpty {
                        Rectangle()
                            .fill(ChromePalette.subtleDivider(increasedContrast: increasedContrast))
                            .frame(height: hairline)
                            .padding(.horizontal, 4)
                            .padding(.top, 8)
                            .padding(.bottom, 4)

                        sectionHeader(L10n.string("Installed on This Mac"))
                        ForEach(model.unaddedDetectedAgents) { agent in
                            detectedQuickAddRow(agent)
                        }
                    }
                }
                .padding(.horizontal, 8)
                .padding(.vertical, 10)
            }

            Rectangle()
                .fill(ChromePalette.subtleDivider(increasedContrast: increasedContrast))
                .frame(height: hairline)

            masterBottomBar
        }
        .background(cardShape.fill(cardBackground))
        .clipShape(cardShape)
        .overlay(cardShape.strokeBorder(cardBorder, lineWidth: hairline))
    }

    private func sectionHeader(_ title: String) -> some View {
        Text(title)
            .font(.system(size: 10.5, weight: .semibold))
            .foregroundStyle(.tertiary)
            .padding(.horizontal, 8)
            .padding(.top, 4)
            .padding(.bottom, 3)
    }

    private func masterProfileRow(id: String, name: String, subtitle: String) -> some View {
        let isSelected = model.selectedProfileID == id
        let isDefault = model.effectiveDefaultProfileID == id
        let displayName = name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            ? L10n.string("Untitled")
            : name

        return Button {
            model.selectProfile(id)
        } label: {
            ChromeInteractiveRow(selected: isSelected, cornerRadius: 8) { _ in
                VStack(alignment: .leading, spacing: 2) {
                    HStack(spacing: 6) {
                        Text(displayName)
                            .font(.system(size: 12.5, weight: isSelected ? .semibold : .medium))
                            .foregroundStyle(isSelected ? Color.accentColor : Color.primary)
                            .lineLimit(1)
                            .truncationMode(.tail)
                        Spacer(minLength: 4)
                        if isDefault {
                            Text(L10n.string("Default"))
                                .font(.system(size: 10, weight: .semibold))
                                .foregroundStyle(isSelected ? Color.accentColor : Color.secondary)
                                .padding(.horizontal, 6)
                                .padding(.vertical, 1.5)
                                .background(
                                    Capsule()
                                        .fill(isSelected
                                              ? Color.accentColor.opacity(0.16)
                                              : ChromePalette.badgeFill(increasedContrast: increasedContrast))
                                )
                        }
                    }
                    if !subtitle.isEmpty {
                        Text(subtitle)
                            .font(.system(size: 11, design: .monospaced))
                            .foregroundStyle(isSelected ? Color.accentColor.opacity(0.76) : Color.secondary)
                            .lineLimit(1)
                            .truncationMode(.middle)
                    }
                }
                .padding(.horizontal, 9)
                .padding(.vertical, 7)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .buttonStyle(.plain)
        .accessibilityLabel(displayName)
        .accessibilityAddTraits(isSelected ? .isSelected : [])
    }

    private func detectedQuickAddRow(_ agent: DetectedAgent) -> some View {
        Button {
            _ = model.addDetectedAgent(agent)
        } label: {
            ChromeInteractiveRow(selected: false, cornerRadius: 8) { hovered in
                HStack(spacing: 6) {
                    Text(agent.displayName)
                        .font(.system(size: 12))
                        .foregroundStyle(hovered ? Color.primary : Color.secondary)
                        .lineLimit(1)
                        .truncationMode(.tail)
                    Spacer(minLength: 4)
                    Text("+ \(L10n.string("Add"))")
                        .font(.system(size: 11, weight: .semibold))
                        .foregroundStyle(Color.accentColor)
                        .lineLimit(1)
                }
                .padding(.horizontal, 9)
                .padding(.vertical, 6)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .buttonStyle(.plain)
        .help(agent.executable)
        .accessibilityLabel(L10n.string("Add %@", agent.displayName))
    }

    private var masterBottomBar: some View {
        HStack(spacing: 2) {
            Menu {
                ForEach(model.agentProtocolPresets) { preset in
                    Button {
                        _ = model.addPresetProfile(preset)
                    } label: {
                        Text(preset.displayName)
                    }
                }
                Divider()
                Button {
                    model.addApiProfile()
                } label: {
                    Label(L10n.string("Custom API"), systemImage: "key")
                }
                Divider()
                Button {
                    _ = model.addCustomProfile()
                } label: {
                    Label(L10n.string("Custom Command"), systemImage: "terminal")
                }
            } label: {
                let shape = RoundedRectangle(cornerRadius: ChromeMetrics.controlRadius, style: .continuous)
                Image(systemName: "plus")
                    .font(.system(size: 12, weight: .regular))
                    .foregroundStyle(addMenuHovered ? .primary : .secondary)
                    .frame(width: 24, height: 24)
                    .background(
                        addMenuHovered
                            ? ChromePalette.controlHoverFill(increasedContrast: increasedContrast)
                            : .clear,
                        in: shape
                    )
                    .contentShape(shape)
            }
            .menuStyle(.button)
            .buttonStyle(.plain)
            .menuIndicator(.hidden)
            .fixedSize()
            .onHover { addMenuHovered = $0 }
            .help(L10n.string("Add Agent"))
            .accessibilityLabel(L10n.string("Add Agent"))

            ChromeIconButton(
                systemImage: "minus",
                help: L10n.string("Remove Selected"),
                size: 24,
                iconSize: 12,
                disabled: model.selectedProfileID == nil
            ) {
                model.deleteSelectedProfile()
            }

            Spacer(minLength: 4)

            if model.agentScanning {
                ProgressView()
                    .controlSize(.mini)
                    .frame(width: 24, height: 24)
                    .accessibilityLabel(L10n.string("Scanning for installed Agents"))
            } else {
                ChromeIconButton(
                    systemImage: "arrow.clockwise",
                    help: L10n.string("Rescan Installed Tools"),
                    size: 24,
                    iconSize: 11.5
                ) {
                    model.refreshDetectedAgents()
                }
            }
        }
        .padding(.horizontal, 8)
        .frame(height: 34)
    }

    // MARK: - Right Detail Pane

    @ViewBuilder
    private var detailPane: some View {
        if let id = model.selectedProfileID {
            ScrollViewReader { reader in
                ScrollView(.vertical) {
                    VStack(alignment: .leading, spacing: 12) {
                        detailHeader(id: id, name: model.selectedProfileName)
                        mainFormCard
                        if let api = model.selectedApiProfile {
                            advancedCard.id("advanced")
                            apiConnectionCard(api)
                        } else {
                            environmentCard
                            connectionTestCard
                        }
                    }
                }
                .scrollEdgeEffectStyle(.soft, for: .vertical)
                .onChange(of: advancedExpanded) { _, expanded in
                    guard expanded else { return }
                    Task { @MainActor in
                        await Task.yield()
                        withAnimation(.easeInOut(duration: 0.14)) {
                            reader.scrollTo("advanced", anchor: .bottom)
                        }
                    }
                }
            }
            .id(id)
        } else {
            VStack(spacing: 10) {
                Image(systemName: "sparkles")
                    .font(.title2)
                    .foregroundStyle(.tertiary)
                Text(L10n.string("No Agent Configured"))
                    .font(.callout.weight(.medium))
                    .foregroundStyle(.primary)
                Text(L10n.string("Add an installed tool or create a custom Agent to start."))
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)
                Button(L10n.string("Add Agent")) {
                    _ = model.addCustomProfile()
                }
                .controlSize(.small)
                .padding(.top, 2)
            }
            .padding(24)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    private func detailHeader(id: String, name: String) -> some View {
        let title = name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            ? L10n.string("Untitled")
            : name
        let isDefault = model.effectiveDefaultProfileID == id

        return HStack(spacing: 8) {
            Text(title)
                .font(.system(size: 15, weight: .semibold))
                .foregroundStyle(.primary)
                .lineLimit(1)
                .truncationMode(.tail)
            Spacer(minLength: 8)
            if isDefault {
                Text(L10n.string("Default Agent"))
                    .font(.system(size: 11.5))
                    .foregroundStyle(.tertiary)
            } else {
                Button(L10n.string("Set Default")) {
                    model.setDefaultProfile(id)
                }
                .buttonStyle(.borderless)
                .font(.system(size: 12, weight: .medium))
                .foregroundStyle(.secondary)
            }
        }
        .padding(.horizontal, 2)
    }

    private var mainFormCard: some View {
        VStack(spacing: 0) {
            formRow(label: L10n.string("Name")) {
                TextField("", text: $model.selectedProfileName, prompt: Text("Codex"))
                    .textFieldStyle(.roundedBorder)
                    .accessibilityLabel(L10n.string("Name"))
            }

            rowDivider

            formRow(label: L10n.string("Protocol")) {
                Picker(L10n.string("Protocol"), selection: adapterBinding) {
                    Text("ACP").tag("acp")
                    Text("Codex").tag("codex")
                    Text("API").tag("api")
                }
                .labelsHidden()
                .pickerStyle(.segmented)
                .fixedSize()
                .accessibilityLabel(L10n.string("Protocol"))
            }

            rowDivider

            if let profile = model.selectedApiProfile {
                apiFormRows(profile)
            } else {
                cliFormRows
            }
        }
        .background(
            RoundedRectangle(cornerRadius: 11, style: .continuous).fill(cardBackground)
        )
        .overlay(
            RoundedRectangle(cornerRadius: 11, style: .continuous).strokeBorder(cardBorder, lineWidth: hairline)
        )
    }

    @ViewBuilder
    private var cliFormRows: some View {
        formRow(label: L10n.string("Command"), alignTop: true) {
            VStack(alignment: .leading, spacing: 5) {
                HStack(spacing: 6) {
                    TextField("", text: $model.agentCommand, prompt: Text("codex"))
                        .textFieldStyle(.roundedBorder)
                        .font(.system(size: 12, design: .monospaced))
                        .accessibilityLabel(L10n.string("Agent command"))
                    Button(L10n.string("Choose…")) {
                        model.chooseAgentCommand()
                    }
                    .controlSize(.regular)
                    .accessibilityLabel(L10n.string("Choose Agent executable"))
                }
                inlineProbeStatus
            }
        }

        rowDivider

        formRow(label: L10n.string("Arguments")) {
            TextField(
                "",
                text: argsTextBinding,
                prompt: Text(L10n.string("Leave blank for defaults"))
            )
            .textFieldStyle(.roundedBorder)
            .font(.system(size: 12, design: .monospaced))
            .accessibilityLabel(L10n.string("Arguments"))
        }

        rowDivider

        formRow(label: L10n.string("Proxy")) {
            Picker(L10n.string("Proxy"), selection: $model.agentProxyMode) {
                Text(L10n.string("Follow System")).tag("follow")
                Text(L10n.string("Direct")).tag("force_direct")
                Text(L10n.string("Custom")).tag("force_proxy")
            }
            .labelsHidden()
            .accessibilityLabel(L10n.string("Proxy"))
        }

        if model.agentProxyMode == "force_proxy" {
            rowDivider
            formRow(label: L10n.string("Proxy URL")) {
                TextField("", text: $model.agentProxyURL, prompt: Text("http://127.0.0.1:7890"))
                    .textFieldStyle(.roundedBorder)
                    .font(.system(size: 12, design: .monospaced))
                    .accessibilityLabel(L10n.string("Proxy URL"))
            }
        }
    }

    private func apiBinding<Value>(_ keyPath: WritableKeyPath<EditableApiAgentProfile, Value>,
                                   default fallback: Value) -> Binding<Value> {
        Binding(get: { model.selectedApiProfile?[keyPath: keyPath] ?? fallback },
                set: { value in model.updateApiProfile { $0[keyPath: keyPath] = value } })
    }

    private func apiTextField(_ label: String, text: Binding<String>, prompt: String = "") -> some View {
        TextField("", text: text, prompt: Text(prompt))
            .font(.system(size: 12, design: .monospaced))
            .textFieldStyle(.roundedBorder)
            .accessibilityLabel(label)
    }

    @ViewBuilder
    private func apiFormRows(_ profile: EditableApiAgentProfile) -> some View {
        formRow(label: L10n.string("Provider")) {
            Picker(L10n.string("Provider"), selection: Binding(
                get: { AgentApiConfiguration.preset(for: model.selectedApiProfile?.info.baseUrl ?? "")?.id ?? "custom" },
                set: model.selectApiProvider
            )) {
                ForEach(AgentApiConfiguration.presets, id: \.id) { preset in
                    Text(preset.displayName).tag(preset.id)
                }
                Divider()
                Text(L10n.string("Custom")).tag("custom")
            }
            .labelsHidden()
        }

        rowDivider
        formRow(label: L10n.string("Format")) {
            Picker(L10n.string("Format"), selection: apiBinding(\.info.format, default: .openAi)) {
                Text(ApiProviderFormat.openAi.displayName).tag(ApiProviderFormat.openAi)
                Text(ApiProviderFormat.anthropic.displayName).tag(ApiProviderFormat.anthropic)
            }
            .labelsHidden()
            .pickerStyle(.segmented)
            .fixedSize()
        }

        rowDivider
        formRow(label: L10n.string("Base URL")) {
            apiTextField(L10n.string("Base URL"), text: apiBinding(\.info.baseUrl, default: ""))
        }

        rowDivider
        formRow(label: L10n.string("API Key"), alignTop: true) {
            let key = Binding(get: {
                if keyVisible && !model.api.hasKeyDraft(profile.id) { return revealedStoredKey }
                return model.api.keyDraft(profile.id)
            }, set: { model.api.setKeyDraft($0, for: profile.id) })
            VStack(alignment: .leading, spacing: 5) {
                HStack(spacing: 6) {
                    Group {
                        if keyVisible {
                            TextField("", text: key)
                        } else {
                            SecureField("", text: key)
                        }
                    }
                    .font(.system(size: 12, design: .monospaced))
                    .textFieldStyle(.roundedBorder)
                    .accessibilityLabel(L10n.string("API Key"))
                    ChromeIconButton(systemImage: keyVisible ? "eye.slash" : "eye",
                        help: keyVisible ? L10n.string("Hide API Key") : L10n.string("Show API Key"),
                        size: 22, iconSize: 12) { toggleKey(profile.id) }
                }
                if model.api.hasStoredKey(profile.id), !model.api.hasKeyDraft(profile.id) {
                    Label(L10n.string("Stored privately on this Mac"), systemImage: "lock")
                        .font(.caption).foregroundStyle(.secondary)
                } else {
                    Text(AgentApiConfiguration.allowsEmptyKey(profile.info.baseUrl) && key.wrappedValue.isEmpty
                        ? L10n.string("Optional for local services") : L10n.string("Saved privately on this Mac when you save settings"))
                        .font(.caption).foregroundStyle(.secondary)
                }
            }
        }

        rowDivider
        formRow(label: L10n.string("Model"), alignTop: true) {
            VStack(alignment: .leading, spacing: 5) {
                HStack(spacing: 6) {
                    apiTextField(L10n.string("Model"), text: apiBinding(\.info.model, default: ""))
                    Button(L10n.string("Fetch")) { model.fetchApiModels() }
                        .disabled(model.api.request != nil)
                    if model.api.request == .models {
                        ProgressView().controlSize(.small)
                        Button(L10n.string("Cancel")) { model.api.cancelRequest() }
                    }
                }
                .popover(isPresented: $modelListVisible, arrowEdge: .bottom) {
                    ScrollView {
                        VStack(alignment: .leading, spacing: 2) {
                            ForEach(model.api.models ?? [], id: \.self) { name in
                                Button {
                                    model.selectApiModel(name)
                                    modelListVisible = false
                                } label: {
                                    HStack {
                                        Text(name)
                                            .font(.system(.body, design: .monospaced))
                                        Spacer()
                                        if name == profile.info.model { Image(systemName: "checkmark") }
                                    }
                                    .contentShape(.rect)
                                }
                                .buttonStyle(.plain)
                                .padding(5)
                            }
                        }
                        .padding(8)
                    }
                    .frame(minWidth: 210, maxWidth: 340, maxHeight: 220)
                }
                if let error = model.api.modelsError {
                    Label(error, systemImage: "exclamationmark.triangle.fill")
                        .font(.caption).foregroundStyle(.orange)
                        .fixedSize(horizontal: false, vertical: true)
                } else if let models = model.api.models {
                    if models.isEmpty {
                        Text(L10n.string("No models returned. Enter a model name manually."))
                            .font(.caption).foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                    } else {
                        Button {
                            modelListVisible = true
                        } label: {
                            HStack(spacing: 4) {
                                Text(L10n.string("Loaded %d models", models.count))
                                Image(systemName: "chevron.down")
                                    .font(.system(size: 8.5, weight: .semibold))
                            }
                            .font(.caption)
                            .foregroundStyle(.secondary)
                        }
                        .buttonStyle(.plain)
                    }
                }
            }
        }

        rowDivider
        formRow(label: L10n.string("Proxy")) {
            Picker(L10n.string("Proxy"), selection: Binding(
                get: { model.selectedApiProfile?.info.proxyMode ?? .follow },
                set: { value in model.updateApiProfile { $0.info.proxyMode = value } }
            )) {
                Text(L10n.string("Follow System")).tag(AgentProxyMode.follow)
                Text(L10n.string("Direct")).tag(AgentProxyMode.forceDirect)
                Text(L10n.string("Custom")).tag(AgentProxyMode.forceProxy)
            }
            .labelsHidden()
        }
        if profile.info.proxyMode == .forceProxy {
            rowDivider
            formRow(label: L10n.string("Proxy URL")) {
                apiTextField(L10n.string("Proxy URL"), text: Binding(
                    get: { model.selectedApiProfile?.info.proxyUrl ?? "" },
                    set: { value in model.updateApiProfile { $0.info.proxyUrl = value } }
                ), prompt: "http://127.0.0.1:7890")
            }
        }
    }

    private func hideKey() {
        keyRevealTask?.cancel()
        keyRevealTask = nil
        revealedStoredKey = ""
        keyVisible = false
    }

    private func toggleKey(_ id: String) {
        if keyVisible {
            hideKey()
            return
        }
        keyVisible = true
        guard model.api.hasStoredKey(id), !model.api.hasKeyDraft(id) else { return }
        keyRevealTask = Task {
            do {
                let key = try await model.api.readStoredKey(id)
                guard !Task.isCancelled, model.selectedProfileID == id else { return }
                revealedStoredKey = key ?? ""
            } catch {
                guard !Task.isCancelled, model.selectedProfileID == id else { return }
                model.api.recordKeyReadError(error)
            }
        }
    }

    private var advancedCard: some View {
        VStack(alignment: .leading, spacing: 0) {
            Button {
                withAnimation(.easeInOut(duration: 0.14)) { advancedExpanded.toggle() }
            } label: {
                HStack(spacing: 6) {
                    Image(systemName: advancedExpanded ? "chevron.down" : "chevron.right")
                        .font(.system(size: 9.5, weight: .semibold))
                        .foregroundStyle(.tertiary)
                        .frame(width: 10)
                    Text(L10n.string("Advanced"))
                        .font(.system(size: 12.5, weight: .medium))
                    Spacer()
                }
                .padding(.horizontal, 14)
                .padding(.vertical, 9)
                .contentShape(.rect)
            }
            .buttonStyle(.plain)
            if advancedExpanded {
                rowDivider
                formRow(label: L10n.string("Reasoning")) {
                    Picker(L10n.string("Reasoning"), selection: apiBinding(\.info.reasoningEffort, default: nil)) {
                        Text(L10n.string("Default")).tag(nil as String?)
                        Text(L10n.string("Low")).tag("low" as String?)
                        Text(L10n.string("Medium")).tag("medium" as String?)
                        Text(L10n.string("High")).tag("high" as String?)
                    }
                    .labelsHidden()
                    .pickerStyle(.segmented)
                    .fixedSize()
                }
                rowDivider
                formRow(label: L10n.string("Temperature")) {
                    apiTextField(L10n.string("Temperature"), text: apiBinding(\.temperature, default: ""),
                        prompt: L10n.string("Optional")).frame(maxWidth: 120)
                }
                rowDivider
                formRow(label: L10n.string("Max Output")) {
                    apiTextField(L10n.string("Max Output"), text: apiBinding(\.maxTokens, default: ""),
                        prompt: L10n.string("Optional")).frame(maxWidth: 120)
                }
                rowDivider
                formRow(label: L10n.string("Max Steps")) {
                    apiTextField(L10n.string("Max Steps"), text: apiBinding(\.maxSteps, default: "16"))
                        .frame(maxWidth: 120)
                }
                rowDivider
                Text(L10n.string("If AGENTS.md is in the folder root, the Agent reads it when you send a message. The app never creates or edits that file."))
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.horizontal, 14)
                    .padding(.vertical, 9)
            }
        }
        .background(cardBackground, in: RoundedRectangle(cornerRadius: 11))
        .overlay(RoundedRectangle(cornerRadius: 11).strokeBorder(cardBorder, lineWidth: hairline))
    }

    private func apiConnectionCard(_ profile: EditableApiAgentProfile) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                Button(L10n.string("Test Connection")) { model.testApiConnection() }
                    .disabled(model.api.request != nil || profile.info.model.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                if model.api.request == .probe {
                    ProgressView().controlSize(.small)
                    Button(L10n.string("Cancel")) { model.api.cancelRequest() }
                }
                Spacer()
            }
            if let error = model.api.validation ?? model.api.requestError {
                Label(error, systemImage: "exclamationmark.triangle.fill")
                    .font(.callout).foregroundStyle(.orange)
                    .fixedSize(horizontal: false, vertical: true)
            } else if let result = model.api.probe {
                Label(L10n.string("%@ · %.2f s", result.model, Double(result.elapsedMs) / 1000),
                      systemImage: "checkmark.circle.fill")
                    .foregroundStyle(.green)
                HStack(spacing: 5) {
                    capability(L10n.string("Streaming"))
                    if result.capabilities.loadSession || result.capabilities.resumeSession { capability(L10n.string("Resume")) }
                    if result.capabilities.interactiveApproval { capability(L10n.string("Approval")) }
                    if result.capabilities.readOnly { capability(L10n.string("Read-Only")) }
                }
            }
        }
        .padding(12)
        .background(cardBackground, in: RoundedRectangle(cornerRadius: 11))
        .overlay(RoundedRectangle(cornerRadius: 11).strokeBorder(cardBorder, lineWidth: hairline))
    }

    private var environmentCard: some View {
        VStack(alignment: .leading, spacing: 0) {
            Button {
                withAnimation(.easeInOut(duration: 0.14)) {
                    envExpanded.toggle()
                }
            } label: {
                HStack(spacing: 6) {
                    Image(systemName: envExpanded ? "chevron.down" : "chevron.right")
                        .font(.system(size: 9.5, weight: .semibold))
                        .foregroundStyle(.tertiary)
                        .frame(width: 10)
                    Text(L10n.string("Environment Variables"))
                        .font(.system(size: 12.5, weight: .medium))
                        .foregroundStyle(.primary)
                    Spacer()
                }
                .padding(.horizontal, 14)
                .padding(.vertical, 9)
                .contentShape(.rect)
            }
            .buttonStyle(.plain)
            .accessibilityLabel(L10n.string("Environment Variables"))

            if envExpanded {
                rowDivider
                VStack(alignment: .leading, spacing: 10) {
                    VStack(alignment: .leading, spacing: 4) {
                        HStack(spacing: 6) {
                            Text(L10n.string("Additional"))
                                .font(.system(size: 12, weight: .medium))
                                .foregroundStyle(.primary)
                            Text(L10n.string("One KEY=VALUE per line, e.g. NO_COLOR=1"))
                                .font(.system(size: 11))
                                .foregroundStyle(.tertiary)
                                .lineLimit(1)
                        }
                        TextEditor(text: $model.agentEnvText)
                            .font(.system(size: 11.5, design: .monospaced))
                            .frame(minHeight: 54, maxHeight: 88)
                            .padding(4)
                            .background(
                                RoundedRectangle(cornerRadius: 7, style: .continuous)
                                    .fill(Color(nsColor: .textBackgroundColor))
                            )
                            .overlay(
                                RoundedRectangle(cornerRadius: 7, style: .continuous)
                                    .strokeBorder(cardBorder, lineWidth: hairline)
                            )
                            .accessibilityLabel(L10n.string("Additional"))
                    }

                    VStack(alignment: .leading, spacing: 4) {
                        HStack(spacing: 6) {
                            Text(L10n.string("Remove"))
                                .font(.system(size: 12, weight: .medium))
                                .foregroundStyle(.primary)
                            Text(L10n.string("One variable name per line, e.g. HTTP_PROXY"))
                                .font(.system(size: 11))
                                .foregroundStyle(.tertiary)
                                .lineLimit(1)
                        }
                        TextEditor(text: $model.agentEnvUnsetText)
                            .font(.system(size: 11.5, design: .monospaced))
                            .frame(minHeight: 46, maxHeight: 76)
                            .padding(4)
                            .background(
                                RoundedRectangle(cornerRadius: 7, style: .continuous)
                                    .fill(Color(nsColor: .textBackgroundColor))
                            )
                            .overlay(
                                RoundedRectangle(cornerRadius: 7, style: .continuous)
                                    .strokeBorder(cardBorder, lineWidth: hairline)
                            )
                            .accessibilityLabel(L10n.string("Remove"))
                    }

                    if let validationError = model.envValidationError {
                        Label(validationError, systemImage: "exclamationmark.triangle")
                            .font(.caption)
                            .foregroundStyle(.red)
                    }
                }
                .padding(.horizontal, 14)
                .padding(.vertical, 12)
            }
        }
        .background(
            RoundedRectangle(cornerRadius: 11, style: .continuous)
                .fill(cardBackground)
        )
        .overlay(
            RoundedRectangle(cornerRadius: 11, style: .continuous)
                .strokeBorder(cardBorder, lineWidth: hairline)
        )
    }

    private var connectionTestCard: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                Button {
                    model.testAgentConnection()
                } label: {
                    if model.agentConnectionTesting {
                        ProgressView().controlSize(.small)
                    } else {
                        Text(L10n.string("Test Connection"))
                    }
                }
                .disabled(model.agentConnectionTesting || model.agentCommand.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                if model.agentConnectionTesting {
                    Button(L10n.string("Cancel")) { model.cancelAgentConnectionTest() }
                }
                Spacer()
            }
            if case let .success(result) = model.agentConnectionResult {
                VStack(alignment: .leading, spacing: 5) {
                    let name = result.serverName ?? (result.adapter == .acp ? "ACP" : "Codex")
                    Label([name, result.serverVersion].compactMap { $0 }.joined(separator: " · "),
                          systemImage: "checkmark.circle.fill")
                        .foregroundStyle(.green)
                    HStack(spacing: 5) {
                        if result.capabilities.loadSession || result.capabilities.resumeSession { capability(L10n.string("Resume")) }
                        if result.capabilities.mcpStdio { capability("MCP") }
                        if result.capabilities.interactiveApproval { capability(L10n.string("Approval")) }
                        if result.capabilities.readOnly { capability(L10n.string("Read-Only")) }
                    }
                }
                .font(.caption)
            } else if model.agentConnectionTesting {
                Label(L10n.string("Testing connection…"), systemImage: "arrow.trianglehead.2.clockwise")
                    .font(.callout)
                    .foregroundStyle(.secondary)
            } else if case let .failure(error) = model.agentConnectionResult {
                Label(AgentProtocolBridge.localizeError(error), systemImage: "exclamationmark.triangle.fill")
                    .font(.callout)
                    .foregroundStyle(.orange)
            } else if let error = model.envValidationError {
                Label(error, systemImage: "exclamationmark.triangle")
                    .font(.callout)
                    .foregroundStyle(.red)
            }
        }
        .padding(12)
        .background(
            RoundedRectangle(cornerRadius: 11, style: .continuous).fill(cardBackground)
        )
        .overlay(
            RoundedRectangle(cornerRadius: 11, style: .continuous)
                .strokeBorder(cardBorder, lineWidth: hairline)
        )
    }

    private func capability(_ title: String) -> some View {
        Text(title).font(.caption2).padding(.horizontal, 7).padding(.vertical, 3)
            .background(Color.secondary.opacity(0.1), in: Capsule())
    }

    private func formRow<Content: View>(
        label: String,
        alignTop: Bool = false,
        @ViewBuilder content: () -> Content
    ) -> some View {
        HStack(alignment: alignTop ? .top : .center, spacing: 12) {
            Text(label)
                .font(.system(size: 12.5))
                .foregroundStyle(.primary)
                .frame(width: model.selectedApiProfile == nil ? 68 : 84, alignment: .leading)
                .padding(.top, alignTop ? 4 : 0)
            content()
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(.horizontal, 14)
        .padding(.vertical, model.selectedApiProfile == nil ? 9 : 7)
    }

    private var rowDivider: some View {
        Rectangle()
            .fill(ChromePalette.subtleDivider(increasedContrast: increasedContrast))
            .frame(height: hairline)
            .padding(.horizontal, model.selectedApiProfile == nil ? 0 : 14)
    }

    @ViewBuilder
    private var inlineProbeStatus: some View {
        if model.agentCommand.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            Text(L10n.string("Enter a command path"))
                .font(.system(size: 11))
                .foregroundStyle(.tertiary)
        } else if let probe = model.probe {
            if probe.available, let executable = probe.executable {
                HStack(spacing: 4.5) {
                    Image(systemName: "checkmark.circle")
                        .font(.system(size: 10.5, weight: .medium))
                    Text(executable)
                        .font(.system(size: 11, design: .monospaced))
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .textSelection(.enabled)
                }
                .foregroundStyle(.green)
            } else {
                HStack(spacing: 4.5) {
                    Image(systemName: "exclamationmark.triangle")
                        .font(.system(size: 10.5, weight: .medium))
                    Text(probeMessage(probe))
                        .font(.system(size: 11))
                        .lineLimit(2)
                }
                .foregroundStyle(.orange)
            }
        } else {
            Text(L10n.string("Checking…"))
                .font(.system(size: 11))
                .foregroundStyle(.tertiary)
        }
    }

    private func probeMessage(_ probe: AgentProbeInfo) -> String {
        guard let key = probe.error else { return L10n.string("Not available") }
        if key.contains("."), !key.contains(" ") {
            return AgentProtocolBridge.localizeErrorKey(key)
        }
        return key
    }
}

private struct ConfigurationSettingsView: View {
    @Bindable var model: SettingsModel

    var body: some View {
        Form {
            Section(L10n.string("Configuration File")) {
                LabeledContent(L10n.string("Path")) {
                    Text(model.configPath)
                        .font(.system(.callout, design: .monospaced))
                        .textSelection(.enabled)
                        .multilineTextAlignment(.trailing)
                }
                HStack(spacing: 10) {
                    Button(L10n.string("Open config.toml")) { model.openConfigFile() }
                        .disabled(model.configPath.isEmpty)
                        .accessibilityLabel(L10n.string("Open config.toml"))
                    Button(L10n.string("Reload from Disk")) { Task { await model.load() } }
                        .accessibilityLabel(L10n.string("Reload configuration from disk"))
                }
            }
            Section(L10n.string("Command Line")) {
                LabeledContent(L10n.string("Command Line Tool")) {
                    cliStatusView
                }
                HStack(spacing: 10) {
                    Button(L10n.string("Link Command Line Tool")) { model.installCLISymlink() }
                        .accessibilityLabel(L10n.string("Link Command Line Tool"))
                    Button(L10n.string("Copy MCP Configuration")) { model.copyMCPConfiguration() }
                        .accessibilityLabel(L10n.string("Copy MCP Configuration"))
                }
                if let message = model.cliMessage {
                    Label(message, systemImage: model.cliMessageIsError ? "exclamationmark.triangle" : "checkmark.circle")
                        .foregroundStyle(model.cliMessageIsError ? Color.red : Color.secondary)
                        .lineLimit(2)
                }
            }
            if !model.diagnostics.isEmpty {
                Section(L10n.string("Diagnostics")) {
                    ForEach(model.diagnostics, id: \.self) { key in
                        Label(L10n.macErrorKey(key), systemImage: "exclamationmark.triangle")
                            .foregroundStyle(.orange)
                    }
                }
            }
        }
        .formStyle(.grouped)
        .onAppear { model.refreshCLIStatus() }
    }

    @ViewBuilder private var cliStatusView: some View {
        switch model.cliStatus {
        case .notInstalled:
            Text(L10n.string("Not linked")).foregroundStyle(.secondary)
        case .linked:
            Label(L10n.string("Linked"), systemImage: "checkmark.circle").foregroundStyle(.green)
        case let .linkedElsewhere(target):
            Text(L10n.string("Linked elsewhere: %@", target))
                .font(.caption)
                .foregroundStyle(.orange)
                .lineLimit(1)
                .truncationMode(.middle)
        case .conflictFile:
            Label(L10n.string("Existing file blocks ~/.local/bin/hortus"), systemImage: "exclamationmark.triangle")
                .foregroundStyle(.orange)
        }
    }
}
