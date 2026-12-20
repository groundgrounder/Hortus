import Foundation
import Testing
@testable import Hortus

@Suite @MainActor
struct LayoutTests {
    @Test func defaultLayoutHasSevenStaticToolsAndOnDemandTerminal() {
        let layout = Layout()
        #expect(Set(layout.staticTools) == Set(StaticTool.allCases))
        #expect(layout.terminalIDs.isEmpty)
        #expect(layout.availableGroups(in: .left).first?.tabs == [.tool(.files), .tool(.search), .tool(.tags)])
        #expect(layout.availableTabs(layout.availableGroups(in: .right)[0]) == [.tool(.outline), .tool(.backlinks), .tool(.changes), .tool(.agent)])
        #expect(layout.availableGroups(in: .right)[0].selected == .tool(.outline))
    }

    @Test func mergeKeepsEveryToolExactlyOnceAndTerminalIdentityStable() {
        let layout = Layout()
        let terminal = UUID()
        layout.add(.terminal(terminal), to: layout.availableGroups(in: .right)[0].id)
        let target = layout.availableGroups(in: .left)[0]
        layout.move(.terminal(terminal), into: target.id)
        #expect(layout.availableGroups(in: .left)[0].selected == .terminal(terminal))
        #expect(layout.terminalIDs == [terminal])
        #expect(layout.terminalIDs.count == 1)
        #expect(Set(layout.staticTools).count == 7)
    }

    @Test func splitKeepsCurrentSelectionAndMergeRetainsAllTools() {
        let layout = Layout()
        let first = layout.availableGroups(in: .left)[0]
        layout.sidebarHeights[.left] = 600
        layout.split(.tool(.files), to: .left, after: first.id)
        #expect(layout.availableGroups(in: .left).map(\.selected) == [.tool(.files), .tool(.search)])
        #expect(layout.availableGroups(in: .left).map(\.tabs) == [[.tool(.files), .tool(.tags)], [.tool(.search)]])
        layout.moveToRegion(.tool(.files), .right)
        #expect(layout.availableGroups(in: .left).map(\.selected) == [.tool(.tags), .tool(.search)])
        #expect(layout.availableGroups(in: .right).first?.selected == .tool(.files))
        layout.mergeGroups(in: .left)
        #expect(layout.availableGroups(in: .left).first?.tabs == [.tool(.tags), .tool(.search)])
    }

    @Test func movingToHiddenOrEmptyRegionRevealsIt() {
        let layout = Layout()
        layout.visible[.right] = false
        #expect(!layout.isShown(.right))
        layout.moveToRegion(.tool(.files), .right)
        #expect(layout.isShown(.right))
        layout.moveToRegion(.tool(.outline), .left)
        #expect(layout.availableGroups(in: .right).map(\.tabs) == [[.tool(.backlinks), .tool(.changes), .tool(.agent), .tool(.files)]])
        let terminal = UUID()
        layout.add(.terminal(terminal), to: layout.availableGroups(in: .left)[0].id)
        layout.moveToRegion(.terminal(terminal), .right)
        #expect(layout.isShown(.right))
        #expect(layout.availableGroups(in: .right)[0].tabs == [.tool(.backlinks), .tool(.changes), .tool(.agent), .tool(.files), .terminal(terminal)])
    }

    @Test func staticToolIsUniqueAndCanBeClosedAndReadded() {
        let layout = Layout()
        let left = layout.availableGroups(in: .left)[0]
        #expect(layout.add(.tool(.files), to: left.id) == false)
        #expect(layout.availableGroups(in: .left)[0].selected == .tool(.files))
        #expect(layout.staticTools.filter { $0 == .files }.count == 1)

        layout.remove(.tool(.files))
        #expect(!layout.staticTools.contains(.files))
        #expect(layout.add(.tool(.files), to: layout.availableGroups(in: .right)[0].id))
        #expect(layout.staticTools.filter { $0 == .files }.count == 1)
        #expect(layout.region(containing: .tool(.files)) == .right)
    }

    @Test func terminalCommandsUseCurrentThenLastUsedTerminal() {
        let layout = Layout()
        let terminal = UUID()
        layout.add(.terminal(terminal), to: layout.availableGroups(in: .right)[0].id)
        #expect(layout.currentTerminalID == terminal)
        layout.select(.tool(.files), in: layout.availableGroups(in: .left)[0].id)
        #expect(layout.currentTerminalID == terminal)
        #expect(layout.terminalVisible)
        layout.setTerminalVisible(false)
        #expect(!layout.terminalVisible)
        layout.setTerminalVisible(true)
        #expect(layout.terminalVisible)
    }

    @Test func dynamicTerminalsAreIndependentAndCloseOnlyOne() {
        let layout = Layout()
        let first = UUID()
        let second = UUID()
        let third = UUID()
        layout.add(.terminal(first), to: layout.availableGroups(in: .right)[0].id)
        layout.add(.terminal(second), to: layout.availableGroups(in: .left)[0].id)
        layout.add(.terminal(third), to: layout.availableGroups(in: .right)[0].id)
        #expect(Set(layout.terminalIDs) == Set([first, second, third]))
        layout.remove(.terminal(second))
        #expect(Set(layout.terminalIDs) == Set([first, third]))
        #expect(layout.region(containing: .terminal(third)) == .right)
        layout.remove(.terminal(first))
        layout.remove(.terminal(third))
        #expect(layout.terminalIDs.isEmpty)
        let restored = layout.state
        #expect(restored.regions["bottom"]?.groups.isEmpty == true)
        #expect(restored.regions.values.flatMap(\.groups).flatMap(\.tabs).filter { $0 == "terminal" }.isEmpty)
    }

    @Test func invalidDropsAndMissingTargetsDoNotLoseTools() {
        let layout = Layout()
        let first = layout.availableGroups(in: .left)[0]
        let terminalID = UUID()
        layout.add(.terminal(terminalID), to: layout.availableGroups(in: .right)[0].id)
        let terminal = ToolID.terminal(terminalID)
        #expect(!layout.canMerge(nil, into: first))
        #expect(!layout.canMerge(.tool(.files), into: first))
        #expect(layout.canMerge(terminal, into: first))
        layout.split(.tool(.files), to: .right)
        #expect(layout.availableGroups(in: .right).count == 1)
        let single = layout.availableGroups(in: .right)[0]
        #expect(!layout.canSplit(.tool(.files), after: single))
        #expect(!layout.canSplit(terminal, after: single))
        let before = layout.state
        layout.move(.tool(.files), into: UUID())
        layout.split(terminal, to: .left, after: UUID())
        layout.select(.tool(.files), in: UUID())
        #expect(layout.state == before)
        let missing = PanelGroup(tabs: [.tool(.search)], selected: .tool(.search))
        #expect(!layout.canMerge(.tool(.outline), into: missing))
        #expect(!layout.canSplit(.tool(.outline), after: missing))
        // 其它窗口的终端载荷不能进入本窗口。
        #expect(!layout.canMerge(.terminal(UUID()), into: first))
    }

    @Test func roundTripKeepsStaticLayoutVisibilityAndOneTerminalPlaceholder() throws {
        let original = Layout()
        original.sidebarHeights[.left] = 600
        original.split(.tool(.files), to: .left)
        let second = UUID()
        original.add(.terminal(second), to: original.availableGroups(in: .right).first?.id)
        original.visible[.right] = false
        original.size[.left] = 310
        let data = try JSONEncoder().encode(original.state)
        let restored = Layout()
        restored.restore(try JSONDecoder().decode(LayoutState.self, from: data))
        #expect(restored.state == original.state)
        #expect(restored.terminalIDs.count == 1)
        #expect(restored.size[.left] == 310)
        #expect(restored.visible[.right] == false)
        #expect(Set(restored.staticTools) == Set(StaticTool.allCases))

        let template = original.persistedState
        let templateRestored = Layout()
        templateRestored.restore(template)
        #expect(templateRestored.terminalIDs.count == 1)
        #expect(template.regions.values.allSatisfy { $0.visible == nil })
        #expect(template.regions.values.flatMap(\.groups).flatMap(\.tabs).allSatisfy {
            ["files", "search", "tags", "outline", "backlinks", "changes", "agent", "terminal"].contains($0)
        })
    }

    @Test func legacyLayoutRestoresKnowledgeToolsAndMigratesBottomIntoRight() throws {
        let legacy = LayoutState(regions: [
            "left": .init(groups: [.init(id: UUID(), tabs: ["tags", "files", "search"], selected: "tags")], visible: false, size: 300),
            "right": .init(groups: [
                .init(id: UUID(), tabs: ["backlinks"], selected: "backlinks"),
                .init(id: UUID(), tabs: ["outline", "changes"], selected: "changes"),
            ], visible: true, size: 240),
            "bottom": .init(groups: [.init(id: UUID(), tabs: ["terminal", "changes"], selected: "terminal")], visible: true, size: 260),
        ])
        let restored = Layout()
        restored.restore(try JSONDecoder().decode(LayoutState.self, from: JSONEncoder().encode(legacy)))
        #expect(restored.availableGroups(in: .left).map(\.tabs) == [[.tool(.tags), .tool(.files), .tool(.search)]])
        #expect(restored.terminalIDs.count == 1)
        let migratedTerminal = restored.terminalIDs[0]
        #expect(restored.region(containing: .terminal(migratedTerminal)) == .right)
        #expect(restored.availableGroups(in: .right).map(\.tabs) == [
            [.tool(.backlinks), .terminal(migratedTerminal)],
            [.tool(.outline), .tool(.changes)],
        ])
        #expect(restored.visible[.left] == false && restored.visible[.right] == true)
        #expect(restored.size[.left] == 300)
        #expect(restored.persistedState.regions["left"]?.groups.first?.selected == "tags")
        #expect(restored.region(containing: .tool(.tags)) == .left)
        #expect(restored.availableGroups(in: .right).first?.selected == .tool(.backlinks))
        #expect(restored.region(containing: .tool(.changes)) == .right)
    }

    @Test func templatesBecomeIndependentForEachNewWindow() {
        let a = Layout()
        a.moveToRegion(.tool(.outline), .left)
        let b = Layout()
        b.restore(a.persistedState)
        // 恢复时的终端是新的运行时 UUID，但静态排布一致。
        #expect(Set(a.staticTools) == Set(b.staticTools))
        #expect(a.region(containing: .tool(.outline)) == b.region(containing: .tool(.outline)))
        b.moveToRegion(.tool(.search), .right)
        #expect(a.region(containing: .tool(.search)) == .left)
        #expect(b.region(containing: .tool(.search)) == .right)
    }
}
