import SwiftUI

/// 当前可用的静态工具。终端实例不属于这里，由 `ToolID.terminal` 表示。
enum StaticTool: String, CaseIterable, Identifiable, Codable, Sendable {
    case files, search, tags, outline, backlinks, changes, agent
    var id: String { rawValue }

    var title: String {
        switch self {
        case .files: L10n.string("Files")
        case .search: L10n.string("Search")
        case .tags: L10n.string("Tags")
        case .backlinks: L10n.string("Backlinks")
        case .outline: L10n.string("Outline")
        case .changes: L10n.string("Changes")
        case .agent: L10n.string("Agent")
        }
    }

    var symbol: String {
        switch self {
        case .files: "folder"
        case .search: "magnifyingglass"
        case .tags: "tag"
        case .backlinks: "link"
        case .outline: "list.bullet.indent"
        case .changes: "arrow.left.arrow.right.square"
        case .agent: "sparkles"
        }
    }
}

/// 一个工具标签：静态工具或带稳定 UUID 的终端实例。
/// 拖动、选中和持久化都只认这个标识；终端进程状态由 `TerminalController` 按 UUID 持有。
enum ToolID: Hashable, Identifiable, Sendable {
    case tool(StaticTool)
    case terminal(UUID)

    var id: String {
        switch self {
        case .tool(let tool): "tool:" + tool.rawValue
        case .terminal(let id): "terminal:" + id.uuidString
        }
    }

    var staticTool: StaticTool? {
        if case .tool(let tool) = self { return tool }
        return nil
    }

    var terminalID: UUID? {
        if case .terminal(let id) = self { return id }
        return nil
    }

    /// 持久化与拖放载荷共用的字符串。终端实例写 UUID，落盘时再换成占位符。
    var token: String {
        switch self {
        case .tool(let tool): tool.rawValue
        case .terminal(let id): "terminal:" + id.uuidString
        }
    }

    var probeName: String {
        switch self {
        case .tool(let tool): "panel-tab-" + tool.rawValue
        case .terminal(let id): "panel-tab-terminal-" + id.uuidString
        }
    }

    init?(dragPayload: String) {
        if dragPayload.hasPrefix("terminal:") {
            guard let id = UUID(uuidString: String(dragPayload.dropFirst("terminal:".count))) else { return nil }
            self = .terminal(id)
        } else if let tool = StaticTool(rawValue: dragPayload) {
            self = .tool(tool)
        } else {
            return nil
        }
    }
}

enum Region: String, CaseIterable, Identifiable, Codable, Sendable {
    case left, right
    var id: String { rawValue }
    var title: String {
        switch self {
        case .left: L10n.string("Left Sidebar")
        case .right: L10n.string("Right Sidebar")
        }
    }
}

/// 区域里的一组工具：叠成标签，一次显示一个。
struct PanelGroup: Identifiable {
    var id = UUID()
    var tabs: [ToolID]
    var selected: ToolID
}

/// 终端在布局里的最后位置；终端全部关闭后仍能记录重启时应创建 Shell 的位置。
private struct TerminalAnchor {
    var region: Region
    var groupID: UUID?
    var index: Int
}

@Observable @MainActor
final class Layout {
    /// 每个窗口独占自己的工具组、顺序和选中状态。
    var groups: [Region: [PanelGroup]] { didSet { onChange?() } }
    var visible: [Region: Bool] = [:] { didSet { onChange?() } }
    var size: [Region: CGFloat] = [:] { didSet { onSizeChange?(); onChange?() } }
    @ObservationIgnored var onChange: (() -> Void)?
    @ObservationIgnored var onSizeChange: (() -> Void)?
    /// 正在拖动的工具；不为空时显示所有可放置的位置。
    var dragging: ToolID?
    /// 最近选择过的工具与终端；只影响命令落到哪个终端，不替代组内的选中状态。
    private(set) var lastSelectedTool: ToolID?
    private(set) var lastTerminalID: UUID?
    private var terminalAnchor: TerminalAnchor?

    init() {
        let rightGroup = PanelGroup(
            tabs: [.tool(.outline), .tool(.backlinks), .tool(.changes), .tool(.agent)],
            selected: .tool(.outline)
        )
        groups = [
            .left: [PanelGroup(tabs: [.tool(.files), .tool(.search), .tool(.tags)], selected: .tool(.files))],
            .right: [rightGroup],
        ]
        visible = [.left: true, .right: true]
        size = [.left: 260, .right: 250]
        lastSelectedTool = .tool(.files)
        lastTerminalID = nil
        terminalAnchor = TerminalAnchor(region: .right, groupID: rightGroup.id, index: rightGroup.tabs.count)
    }

    func reset() {
        let rightGroup = PanelGroup(
            tabs: [.tool(.outline), .tool(.backlinks), .tool(.changes), .tool(.agent)],
            selected: .tool(.outline)
        )
        groups = [
            .left: [PanelGroup(tabs: [.tool(.files), .tool(.search), .tool(.tags)], selected: .tool(.files))],
            .right: [rightGroup],
        ]
        visible = [.left: true, .right: true]
        size = [.left: 260, .right: 250]
        dragging = nil
        lastSelectedTool = .tool(.files)
        lastTerminalID = nil
        terminalAnchor = TerminalAnchor(region: .right, groupID: rightGroup.id, index: rightGroup.tabs.count)
    }

    func groups(in region: Region) -> [PanelGroup] { groups[region] ?? [] }

    func availableTabs(_ group: PanelGroup) -> [ToolID] { group.tabs }

    /// 过滤空组，并为不可见的选中项恢复一个可用标签。
    func availableGroups(in region: Region) -> [PanelGroup] {
        groups(in: region).compactMap { group in
            let tabs = availableTabs(group)
            guard let first = tabs.first else { return nil }
            return PanelGroup(id: group.id, tabs: tabs, selected: tabs.contains(group.selected) ? group.selected : first)
        }
    }

    func isShown(_ region: Region) -> Bool { (visible[region] ?? true) && !availableGroups(in: region).isEmpty }

    func region(containing tool: ToolID) -> Region? {
        Region.allCases.first { region in self.groups(in: region).contains { $0.tabs.contains(tool) } }
    }

    func group(containing tool: ToolID) -> PanelGroup? {
        Region.allCases.lazy.compactMap { region in
            self.groups(in: region).first { $0.tabs.contains(tool) }
        }.first
    }

    func locateTool(_ tool: ToolID) -> (Region, Int)? {
        for region in Region.allCases {
            if let index = groups(in: region).firstIndex(where: { $0.tabs.contains(tool) }) { return (region, index) }
        }
        return nil
    }

    /// 窗口内全部终端实例，按区域和标签顺序排列。
    var terminalIDs: [UUID] {
        Region.allCases.flatMap { region in
            groups(in: region).flatMap { $0.tabs.compactMap(\.terminalID) }
        }
    }

    var staticTools: [StaticTool] {
        Region.allCases.flatMap { region in
            groups(in: region).flatMap { $0.tabs.compactMap(\.staticTool) }
        }
    }

    /// 最近选中的终端；静态工具选中时回落到上次使用的终端。
    var currentTerminalID: UUID? {
        if case .terminal(let id) = lastSelectedTool, terminalIDs.contains(id) { return id }
        return lastTerminalID
    }

    var terminalVisible: Bool {
        guard let id = currentTerminalID ?? terminalIDs.first,
              let region = region(containing: .terminal(id)), isShown(region) else { return false }
        return groups(in: region).contains { $0.tabs.contains(.terminal(id)) && $0.selected == .terminal(id) }
    }

    /// 加号或命令新建终端时的默认组：优先当前终端所在组，否则右侧栏主组。
    var defaultTerminalGroupID: UUID? {
        if let id = currentTerminalID ?? terminalIDs.first, let group = group(containing: .terminal(id)) { return group.id }
        return groups(in: .right).first?.id
    }

    // MARK: 选中与显示

    func select(_ tool: ToolID, in groupID: UUID) {
        guard let (region, index) = locate(groupID: groupID),
              groups(in: region)[index].tabs.contains(tool) else { return }
        groups[region]![index].selected = tool
        noteSelection(tool)
    }

    /// 显示并激活窗口内的工具；找不到时返回 false。
    @discardableResult
    func reveal(_ tool: ToolID) -> Bool {
        guard let (region, index) = locateTool(tool) else { return false }
        groups[region]![index].selected = tool
        visible[region] = true
        noteSelection(tool)
        return true
    }

    func setTerminalVisible(_ shown: Bool) {
        guard let id = currentTerminalID ?? terminalIDs.first else { return }
        if shown {
            reveal(.terminal(id))
        } else if let region = region(containing: .terminal(id)) {
            visible[region] = false
        }
    }

    /// 显示区域；区域为空时补一个默认工具，保证 + 始终可达。
    @discardableResult
    func ensureGroup(in region: Region) -> ToolID? {
        visible[region] = true
        guard availableGroups(in: region).isEmpty else { return nil }
        let preferred: [StaticTool] = switch region {
        case .left: [.files, .search, .tags, .outline, .backlinks, .changes, .agent]
        case .right: [.outline, .backlinks, .changes, .agent, .files, .search, .tags]
        }
        let present = Set(staticTools)
        let tool = preferred.first { !present.contains($0) }
            .map(ToolID.tool) ?? .terminal(UUID())
        if let first = groups(in: region).first {
            add(tool, to: first.id)
        } else {
            add(tool, in: region)
        }
        return tool
    }

    // MARK: 落点是否有效（无效的位置不高亮）

    func canMerge(_ tool: ToolID?, into group: PanelGroup) -> Bool {
        guard let tool, locateTool(tool) != nil, locate(groupID: group.id) != nil else { return false }
        return !availableTabs(group).isEmpty && !group.tabs.contains(tool)
    }

    /// 左右侧栏单组架构下不支持组内多组拆分，恒返回 `false`。
    func canSplit(_ tool: ToolID?, after group: PanelGroup) -> Bool {
        _ = (tool, group)
        return false
    }

    // MARK: 操作

    /// 添加工具：静态工具在窗口内唯一，重复添加只显示已有项。
    @discardableResult
    func add(_ tool: ToolID, to groupID: UUID? = nil) -> Bool {
        if let staticTool = tool.staticTool, let existing = staticTools.first(where: { $0 == staticTool }) {
            reveal(.tool(existing))
            return false
        }
        guard let located = groupID.flatMap({ locate(groupID: $0) })
            ?? groups(in: .right).indices.first.map({ (.right, $0) }) else {
            groups[.right] = [PanelGroup(tabs: [tool], selected: tool)]
            visible[.right] = true
            noteSelection(tool)
            return true
        }
        let (region, index) = located
        if !groups[region]![index].tabs.contains(tool) {
            groups[region]![index].tabs.append(tool)
        }
        groups[region]![index].selected = tool
        visible[region] = true
        noteSelection(tool)
        return true
    }

    /// 添加工具到指定侧栏：若该侧已有工具组则直接并入唯一首组，为空时创建唯一组。
    @discardableResult
    func add(_ tool: ToolID, in region: Region) -> Bool {
        if let staticTool = tool.staticTool, let existing = staticTools.first(where: { $0 == staticTool }) {
            reveal(.tool(existing))
            return false
        }
        if let existingGroup = groups(in: region).first {
            return add(tool, to: existingGroup.id)
        }
        groups[region] = [PanelGroup(tabs: [tool], selected: tool)]
        visible[region] = true
        noteSelection(tool)
        return true
    }

    /// 拖到某组的标签栏或内容区：并入该组。
    func move(_ tool: ToolID, into groupID: UUID) {
        guard locateTool(tool) != nil, locate(groupID: groupID) != nil else { return }
        if let (region, index) = locate(groupID: groupID), groups(in: region)[index].tabs.contains(tool) {
            groups[region]![index].selected = tool
            noteSelection(tool)
            return
        }
        detach(tool)
        guard let (region, index) = locate(groupID: groupID) else { return }
        groups[region]![index].tabs.append(tool)
        groups[region]![index].selected = tool
        noteSelection(tool)
    }

    /// 兼容入口：单组架构下收敛为并入目标侧栏唯一组，绝不在同侧创建第 2 组。
    func split(_ tool: ToolID, to region: Region, after groupID: UUID? = nil) {
        guard locateTool(tool) != nil else { return }
        if let id = groupID {
            guard let (targetRegion, _) = locate(groupID: id), targetRegion == region else { return }
        }
        moveToRegion(tool, region)
    }

    /// "移动到…"菜单及侧栏拖放落点：并入目标区域唯一组；区域为空时创建唯一组。
    func moveToRegion(_ tool: ToolID, _ region: Region) {
        guard locateTool(tool) != nil else { return }
        if let primary = availableGroups(in: region).first {
            move(tool, into: primary.id)
        } else {
            detach(tool)
            groups[region] = [PanelGroup(tabs: [tool], selected: tool)]
            noteSelection(tool)
        }
        visible[region] = true
    }

    /// 关闭工具；组空后移除，区域因此隐藏时仍可由工具栏的 + 路径重新建立。
    func remove(_ tool: ToolID) {
        guard let (region, index) = locateTool(tool) else { return }
        rememberTerminalPosition()
        var group = groups(in: region)[index]
        let position = group.tabs.firstIndex(of: tool) ?? 0
        group.tabs.removeAll { $0 == tool }
        if group.tabs.isEmpty {
            groups[region] = groups(in: region).filter { $0.id != group.id }
        } else {
            if group.selected == tool { group.selected = group.tabs[min(position, group.tabs.count - 1)] }
            groups[region]![index] = group
        }
        if lastSelectedTool == tool { lastSelectedTool = nil }
        if let id = tool.terminalID, lastTerminalID == id { lastTerminalID = terminalIDs.first }
    }

    /// 换库或复位时只保留一个终端工具。
    func keepOnlyTerminal(_ id: UUID) {
        for terminal in terminalIDs where terminal != id {
            removeTerminalTool(terminal)
        }
        rememberTerminalPosition()
    }

    func removeAllTerminalTools() {
        rememberTerminalPosition()
        for id in terminalIDs { removeTerminalTool(id) }
        lastTerminalID = nil
    }

    /// 在默认位置加入一个新终端工具；用于布局复位或模板实例化。
    func insertTerminal(_ id: UUID) {
        if let anchor = terminalAnchor, let located = anchor.groupID.flatMap({ locate(groupID: $0) }) {
            add(.terminal(id), to: groups(in: located.0)[located.1].id)
        } else {
            add(.terminal(id))
        }
        lastTerminalID = id
    }

    private func removeTerminalTool(_ id: UUID) {
        remove(.terminal(id))
    }

    private func detach(_ tool: ToolID) {
        rememberTerminalPosition()
        for region in Region.allCases {
            groups[region] = groups(in: region).compactMap { group in
                var updated = group
                updated.tabs.removeAll { $0 == tool }
                if updated.tabs.isEmpty { return nil }
                if updated.selected == tool { updated.selected = updated.tabs[0] }
                return updated
            }
        }
    }

    private func locate(groupID: UUID) -> (Region, Int)? {
        for region in Region.allCases {
            if let index = groups(in: region).firstIndex(where: { $0.id == groupID }) { return (region, index) }
        }
        return nil
    }

    private func noteSelection(_ tool: ToolID) {
        lastSelectedTool = tool
        if case .terminal(let id) = tool { lastTerminalID = id }
        rememberTerminalPosition()
    }

    private func rememberTerminalPosition() {
        guard let id = currentTerminalID ?? terminalIDs.first,
              let (region, index) = locateTool(.terminal(id)) else { return }
        let group = groups(in: region)[index]
        terminalAnchor = TerminalAnchor(region: region, groupID: group.id,
                                        index: group.tabs.firstIndex(of: .terminal(id)) ?? group.tabs.count)
    }
}

/// 使用字符串字典，保证 TOML/JSON 与其他平台共享同一布局格式。
/// 终端实例只以 `"terminal"` 占位记录位置，UUID 不进入配置或会话。
struct LayoutState: Codable, Equatable {
    struct Group: Codable, Equatable {
        var id: UUID
        var tabs: [String]
        var selected: String

        init(id: UUID, tabs: [String], selected: String) {
            self.id = id
            self.tabs = tabs
            self.selected = selected
        }

        private enum CodingKeys: String, CodingKey {
            case id, tabs, selected
        }

        init(from decoder: Decoder) throws {
            let container = try decoder.container(keyedBy: CodingKeys.self)
            if let uuid = try? container.decode(UUID.self, forKey: .id) {
                id = uuid
            } else if let raw = try? container.decode(String.self, forKey: .id),
                      let parsed = UUID(uuidString: raw) {
                id = parsed
            } else {
                id = UUID()
            }
            tabs = (try? container.decode([String].self, forKey: .tabs)) ?? []
            selected = (try? container.decode(String.self, forKey: .selected)) ?? tabs.first ?? ""
        }
    }
    struct RegionState: Codable, Equatable {
        var groups: [Group]
        var visible: Bool?
        var size: Double
    }
    var regions: [String: RegionState]
}

extension Layout {
    /// 写入 layout.toml 的默认模板：只有静态工具和默认终端位置。
    var persistedState: LayoutState { encodedState(includeVisible: false) }

    /// 会话里的每窗口布局：保留静态工具、隐藏兼容项、可见性和尺寸。
    var state: LayoutState { encodedState(includeVisible: true) }

    /// 共享配置契约 `crates/hortus-config` 要求落盘始终包含合法的 `bottom` 占位键（允许空组）。
    private static let legacyBottomPlaceholderSize: Double = 230

    private func encodedState(includeVisible: Bool) -> LayoutState {
        var encoded: [String: LayoutState.RegionState] = [:]
        var terminalWritten = false
        for region in Region.allCases {
            var list: [LayoutState.Group] = []
            for group in groups(in: region) {
                var tabs: [String] = []
                for tool in group.tabs {
                    switch tool {
                    case .tool(let staticTool):
                        tabs.append(staticTool.rawValue)
                    case .terminal:
                        if !terminalWritten {
                            terminalWritten = true
                            tabs.append("terminal")
                        }
                    }
                }
                guard !tabs.isEmpty, let selected = encodedSelection(group.selected, in: tabs) else { continue }
                list.append(LayoutState.Group(id: group.id, tabs: tabs, selected: selected))
            }
            let fallbackSize: Double = region == .left ? 260 : 250
            encoded[region.rawValue] = LayoutState.RegionState(
                groups: list,
                visible: includeVisible ? (visible[region] ?? false) : nil,
                size: Double(size[region] ?? CGFloat(fallbackSize))
            )
        }
        encoded["bottom"] = LayoutState.RegionState(
            groups: [],
            visible: includeVisible ? false : nil,
            size: Self.legacyBottomPlaceholderSize
        )
        return LayoutState(regions: encoded)
    }

    private func encodedSelection(_ selected: ToolID, in tabs: [String]) -> String? {
        if case .terminal = selected, tabs.contains("terminal") { return "terminal" }
        if let staticTool = selected.staticTool, tabs.contains(staticTool.rawValue) { return staticTool.rawValue }
        return tabs.first
    }

    func restore(_ state: LayoutState) {
        var restored: [Region: [PanelGroup]] = [:]
        var usedTerminal = false
        var seenStatic = Set<StaticTool>()
        for region in Region.allCases {
            guard let value = state.regions[region.rawValue] else { continue }
            var mergedTabs: [ToolID] = []
            var primaryID: UUID?
            var primarySelectedName: String?
            // 旧多组配置按组顺序与组内标签顺序无损合并平铺为该侧单一工具组，
            // 保留首个非空主组的 id 与原选中项（若不在标签内则回退首项）。
            for group in value.groups {
                var groupTabs: [ToolID] = []
                for raw in group.tabs {
                    if let tool = StaticTool(rawValue: raw) {
                        if seenStatic.insert(tool).inserted { groupTabs.append(.tool(tool)) }
                    } else if raw == "terminal" {
                        if !usedTerminal {
                            usedTerminal = true
                            groupTabs.append(.terminal(UUID()))
                        }
                    }
                }
                guard !groupTabs.isEmpty else { continue }
                if primaryID == nil {
                    primaryID = group.id
                    primarySelectedName = group.selected
                }
                mergedTabs.append(contentsOf: groupTabs)
            }
            if !mergedTabs.isEmpty, let id = primaryID {
                let selected = primarySelectedName.flatMap { name in
                    mergedTabs.first { persistedName($0) == name }
                } ?? mergedTabs[0]
                restored[region] = [PanelGroup(id: id, tabs: mergedTabs, selected: selected)]
            }
            if let shown = value.visible { visible[region] = shown }
            size[region] = CGFloat(value.size)
        }

        // 旧盘兼容：将历史 layout.toml / session.toml 里 `regions["bottom"]` 的静态工具与终端
        // 去重迁入右侧栏，且保持原有右侧栏选中项不丢失。
        if let legacyBottom = state.regions["bottom"] {
            var migrated: [ToolID] = []
            for group in legacyBottom.groups {
                for raw in group.tabs {
                    if let tool = StaticTool(rawValue: raw) {
                        if seenStatic.insert(tool).inserted {
                            migrated.append(.tool(tool))
                        }
                    } else if raw == "terminal" {
                        if !usedTerminal {
                            usedTerminal = true
                            migrated.append(.terminal(UUID()))
                        }
                    }
                }
            }
            if !migrated.isEmpty {
                if var rightGroups = restored[.right], !rightGroups.isEmpty {
                    rightGroups[0].tabs.append(contentsOf: migrated)
                    restored[.right] = rightGroups
                } else {
                    restored[.right] = [PanelGroup(tabs: migrated, selected: migrated[0])]
                }
            }
        }

        for (tool, region) in [(StaticTool.tags, Region.left), (.backlinks, .right)]
            where !seenStatic.contains(tool) {
            let tab = ToolID.tool(tool)
            if var regionGroups = restored[region], !regionGroups.isEmpty {
                if tool == .backlinks, let index = regionGroups[0].tabs.firstIndex(of: .tool(.outline)) {
                    regionGroups[0].tabs.insert(tab, at: index + 1)
                } else {
                    regionGroups[0].tabs.append(tab)
                }
                restored[region] = regionGroups
            } else {
                restored[region] = [PanelGroup(tabs: [tab], selected: tab)]
            }
        }
        groups = restored
        lastTerminalID = terminalIDs.first
        lastSelectedTool = groups(in: .left).first?.selected ?? groups(in: .right).first?.selected
        terminalAnchor = nil
        rememberTerminalPosition()
    }

    private func persistedName(_ tool: ToolID) -> String {
        switch tool {
        case .terminal: "terminal"
        case .tool(let staticTool): staticTool.rawValue
        }
    }
}
