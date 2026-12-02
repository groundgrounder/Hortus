import AppKit
import CoreGraphics
import HortusCore
import HortusApple
import ImageIO
import Testing
@testable import Hortus

@Suite(.serialized) @MainActor
struct PolishTests {
    static let root = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent()
        .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
    static func mathService() -> MathService {
        MathService(resourceDirectory: root.appendingPathComponent("apps/macos/Resources/Fonts/KaTeX"))
    }

    // MARK: 3.3 居中舒适最大列宽

    @Test func readingAndEditingShareCenteredColumnWidthAndMmdFillsWideWindow() async throws {
        #expect(ReadingColumnLayout.targetWidth(fontSize: 12) == 760)
        #expect(ReadingColumnLayout.targetWidth(fontSize: 15) == 840)
        #expect(ReadingColumnLayout.targetWidth(fontSize: 20) == 960)
        #expect(ReadingColumnLayout.horizontalInset(availableWidth: 1400, fontSize: 15, isMmd: false, isEmbedded: false) == 280)
        #expect(ReadingColumnLayout.horizontalInset(availableWidth: 680, fontSize: 15, isMmd: false, isEmbedded: false) == 30)
        #expect(ReadingColumnLayout.horizontalInset(availableWidth: 1400, fontSize: 15, isMmd: true, isEmbedded: false) == 30)

        let source = "# Title\n\nBody paragraph.\n"
        let reading = try ReadingTests.Fixture(source)
        let editing = try EditingTests.Fixture(source)
        reading.editing.window.setContentSize(NSSize(width: 1400, height: 600))
        editing.window.setContentSize(NSSize(width: 1400, height: 600))
        try await reading.start()
        try await editing.ready()
        reading.view.layoutSubtreeIfNeeded()
        editing.view.layoutSubtreeIfNeeded()
        #expect(abs(reading.view.textContainerInset.width - editing.view.textContainerInset.width) < 0.5)
        #expect(abs(reading.view.layoutContentWidth - 840) <= 1)
        #expect(abs(editing.view.layoutContentWidth - 840) <= 1)

        reading.editing.window.setContentSize(NSSize(width: 680, height: 600))
        editing.window.setContentSize(NSSize(width: 680, height: 600))
        reading.view.layoutSubtreeIfNeeded()
        editing.view.layoutSubtreeIfNeeded()
        #expect(reading.view.textContainerInset.width == 30)
        #expect(editing.view.textContainerInset.width == 30)
        await reading.close()
        await editing.close()

        let mmd = try EditingTests.Fixture("flowchart LR\n  A --> B\n", path: "arch.mmd")
        mmd.window.setContentSize(NSSize(width: 1400, height: 600))
        try await mmd.ready()
        mmd.view.layoutSubtreeIfNeeded()
        #expect(mmd.view.textContainerInset.width == 30)
        #expect(mmd.view.layoutContentWidth >= 1300)
        await mmd.close()
    }

    // MARK: 3.4 块级公式与表格垂直滚轮透传

    private static func makeScrollEvent(
        dx: Int32,
        dy: Int32,
        phase: CGScrollPhase? = nil,
        momentumPhase: CGMomentumScrollPhase? = nil,
        continuous: Bool = true,
        shift: Bool = false,
        timestamp: TimeInterval? = nil
    ) throws -> NSEvent {
        let units: CGScrollEventUnit = continuous ? .pixel : .line
        let cg = try #require(CGEvent(scrollWheelEvent2Source: nil, units: units, wheelCount: 2, wheel1: dy, wheel2: dx, wheel3: 0))
        cg.setIntegerValueField(.scrollWheelEventIsContinuous, value: continuous ? 1 : 0)
        cg.setIntegerValueField(.scrollWheelEventScrollPhase, value: Int64(phase?.rawValue ?? 0))
        cg.setIntegerValueField(.scrollWheelEventMomentumPhase, value: Int64(momentumPhase?.rawValue ?? 0))
        if shift { cg.flags = .maskShift }
        if let timestamp {
            cg.timestamp = CGEventTimestamp((timestamp * 1_000_000_000.0).rounded())
        } else {
            cg.timestamp = CGEventTimestamp(DispatchTime.now().uptimeNanoseconds)
        }
        return try #require(NSEvent(cgEvent: cg))
    }

    @Test func formulaScrollViewPassesVerticalWheelToOuterResponder() throws {
        final class OuterScrollProbe: NSScrollView {
            var forwardedEvents: [NSEvent] = []
            override func scrollWheel(with event: NSEvent) {
                forwardedEvents.append(event)
            }
        }
        let outer = OuterScrollProbe(frame: NSRect(x: 0, y: 0, width: 400, height: 300))
        let inner = FormulaScrollView(frame: NSRect(x: 0, y: 0, width: 300, height: 80))
        let wideDoc = NSView(frame: NSRect(x: 0, y: 0, width: 900, height: 80))
        inner.documentView = wideDoc
        outer.addSubview(inner)

        #expect(inner.verticalScrollElasticity == .none)
        #expect(!inner.hasVerticalScroller)

        let verticalEvent = try Self.makeScrollEvent(dx: 0, dy: -24, continuous: true)
        inner.scrollWheel(with: verticalEvent)
        #expect(outer.forwardedEvents.count == 1)

        // 传统非精确鼠标滚轮垂直滚动应透传给外层。
        let mouseVertical = try Self.makeScrollEvent(dx: 0, dy: -3, continuous: false)
        #expect(!mouseVertical.hasPreciseScrollingDeltas)
        inner.scrollWheel(with: mouseVertical)
        #expect(outer.forwardedEvents.count == 2)

        // 横向可滚且以横向为主时不透传。
        inner.contentView.scroll(to: CGPoint(x: 100, y: 0))
        let horizontalEvent = try Self.makeScrollEvent(dx: -24, dy: 0, continuous: true)
        inner.scrollWheel(with: horizontalEvent)
        #expect(outer.forwardedEvents.count == 2)

        // Shift + 传统鼠标滚轮横向滚动时由内层处理。
        let shiftMouseWheel = try Self.makeScrollEvent(dx: 0, dy: -3, continuous: false, shift: true)
        inner.scrollWheel(with: shiftMouseWheel)
        #expect(outer.forwardedEvents.count == 2)

        // 横向抵边时带垂直分量的斜向滚轮不阻断外层垂直滚动。
        inner.contentView.scroll(to: CGPoint(x: 0, y: 0))
        let leadingEdgeDiagonal = try Self.makeScrollEvent(dx: 12, dy: -4, continuous: true)
        inner.scrollWheel(with: leadingEdgeDiagonal)
        #expect(outer.forwardedEvents.count == 3)

        inner.contentView.scroll(to: CGPoint(x: 600, y: 0))
        let trailingEdgeDiagonal = try Self.makeScrollEvent(dx: -12, dy: -4, continuous: true)
        inner.scrollWheel(with: trailingEdgeDiagonal)
        #expect(outer.forwardedEvents.count == 4)
    }

    @Test func formulaScrollViewLocksFullTrackpadGestureLifecycleAndMomentum() throws {
        final class OuterScrollProbe: NSScrollView {
            var phases: [NSEvent.Phase] = []
            var momentumPhases: [NSEvent.Phase] = []
            override func scrollWheel(with event: NSEvent) {
                if !event.phase.isEmpty { phases.append(event.phase) }
                if !event.momentumPhase.isEmpty { momentumPhases.append(event.momentumPhase) }
            }
        }
        let outer = OuterScrollProbe(frame: NSRect(x: 0, y: 0, width: 400, height: 300))
        let inner = FormulaScrollView(frame: NSRect(x: 0, y: 0, width: 300, height: 80))
        inner.borderType = .noBorder
        inner.documentView = NSView(frame: NSRect(x: 0, y: 0, width: 900, height: 80))
        outer.addSubview(inner)
        inner.contentView.scroll(to: CGPoint(x: 100, y: 0))

        // 1) 零增量 mayBegin/began + 起手微斜抖动 + 垂直主导 changed + 后续斜帧 + ended + momentum 全周期必须全部锁给外层。
        let verticalGesture = [
            try Self.makeScrollEvent(dx: 0, dy: 0, phase: .mayBegin),
            try Self.makeScrollEvent(dx: -1, dy: 0, phase: .began),
            try Self.makeScrollEvent(dx: 0, dy: -16, phase: .changed),
            try Self.makeScrollEvent(dx: -6, dy: -2, phase: .changed),
            try Self.makeScrollEvent(dx: 0, dy: 0, phase: .ended),
            try Self.makeScrollEvent(dx: 0, dy: -14, momentumPhase: .begin),
            try Self.makeScrollEvent(dx: -4, dy: -6, momentumPhase: .continuous),
            try Self.makeScrollEvent(dx: 0, dy: 0, momentumPhase: .end),
        ]
        for event in verticalGesture { inner.scrollWheel(with: event) }
        #expect(outer.phases == [.mayBegin, .began, .changed, .changed, .ended])
        #expect(outer.momentumPhases == [.began, .changed, .ended])

        // 2) 手势复位后，水平主导触控板手势（含零增量初帧）全周期锁给内层，外层零拦截。
        outer.phases.removeAll()
        outer.momentumPhases.removeAll()
        let horizontalGesture = [
            try Self.makeScrollEvent(dx: 0, dy: 0, phase: .mayBegin),
            try Self.makeScrollEvent(dx: 0, dy: 0, phase: .began),
            try Self.makeScrollEvent(dx: -18, dy: -2, phase: .changed),
            try Self.makeScrollEvent(dx: -3, dy: -5, phase: .changed),
            try Self.makeScrollEvent(dx: 0, dy: 0, phase: .ended),
            try Self.makeScrollEvent(dx: -10, dy: 0, momentumPhase: .begin),
            try Self.makeScrollEvent(dx: -4, dy: 0, momentumPhase: .continuous),
            try Self.makeScrollEvent(dx: 0, dy: 0, momentumPhase: .end),
        ]
        for event in horizontalGesture { inner.scrollWheel(with: event) }
        #expect(outer.phases.isEmpty)
        #expect(outer.momentumPhases.isEmpty)

        // 3) 处于横向左边界时，向边界外推且带垂直分量的手势直接锁给外层，不阻断垂直滚动。
        inner.contentView.scroll(to: .zero)
        let edgeGesture = [
            try Self.makeScrollEvent(dx: 0, dy: 0, phase: .mayBegin),
            try Self.makeScrollEvent(dx: 0, dy: 0, phase: .began),
            try Self.makeScrollEvent(dx: 14, dy: -4, phase: .changed),
            try Self.makeScrollEvent(dx: 0, dy: 0, phase: .ended),
        ]
        for event in edgeGesture { inner.scrollWheel(with: event) }
        #expect(outer.phases == [.mayBegin, .began, .changed, .ended])
    }

    @Test func formulaScrollViewIgnoresStaleTouchAndMomentumWhenExternalVerticalMomentumEnters() throws {
        final class OuterScrollProbe: NSScrollView {
            var phases: [NSEvent.Phase] = []
            var momentumPhases: [NSEvent.Phase] = []
            var momentumDeltasY: [CGFloat] = []
            override func scrollWheel(with event: NSEvent) {
                if !event.phase.isEmpty { phases.append(event.phase) }
                if !event.momentumPhase.isEmpty {
                    momentumPhases.append(event.momentumPhase)
                    momentumDeltasY.append(event.scrollingDeltaY)
                }
            }
        }
        let outer = OuterScrollProbe(frame: NSRect(x: 0, y: 0, width: 400, height: 300))
        let inner = FormulaScrollView(frame: NSRect(x: 0, y: 0, width: 300, height: 80))
        inner.borderType = .noBorder
        inner.documentView = NSView(frame: NSRect(x: 0, y: 0, width: 900, height: 80))
        outer.addSubview(inner)
        inner.contentView.scroll(to: CGPoint(x: 120, y: 0))

        // 1) 无惯性横向拖动结束后，1.0s 后外部垂直惯性滑入，全部动量帧必须透传给外层。
        let t0: TimeInterval = 100.0
        let slowDragEnd = try Self.makeScrollEvent(dx: 0, dy: 0, phase: .ended, timestamp: t0)
        let slowHorizontalDrag = [
            try Self.makeScrollEvent(dx: 0, dy: 0, phase: .mayBegin, timestamp: t0 - 0.03),
            try Self.makeScrollEvent(dx: 0, dy: 0, phase: .began, timestamp: t0 - 0.02),
            try Self.makeScrollEvent(dx: -18, dy: 0, phase: .changed, timestamp: t0 - 0.01),
            slowDragEnd,
        ]
        for event in slowHorizontalDrag { inner.scrollWheel(with: event) }
        #expect(outer.phases.isEmpty)
        #expect(outer.momentumPhases.isEmpty)

        let extAfterSlow1 = try Self.makeScrollEvent(dx: 0, dy: -24, momentumPhase: .continuous, timestamp: t0 + 1.0)
        let extAfterSlow2 = try Self.makeScrollEvent(dx: 0, dy: 0, momentumPhase: .end, timestamp: t0 + 1.02)
        #expect(abs((extAfterSlow1.timestamp - slowDragEnd.timestamp) - 1.0) < 0.01)
        inner.scrollWheel(with: extAfterSlow1)
        inner.scrollWheel(with: extAfterSlow2)
        #expect(outer.momentumPhases == [.changed, .ended])
        #expect(outer.momentumDeltasY == [-24, 0])

        // 2) 横向惯性在 momentum.begin 后中断（未收 momentum.end），1.0s 后外部垂直惯性滑入，同样全部透传给外层。
        outer.phases.removeAll()
        outer.momentumPhases.removeAll()
        outer.momentumDeltasY.removeAll()
        let t1: TimeInterval = 200.0
        let interruptedHorizontal = [
            try Self.makeScrollEvent(dx: 0, dy: 0, phase: .mayBegin, timestamp: t1 - 0.03),
            try Self.makeScrollEvent(dx: 0, dy: 0, phase: .began, timestamp: t1 - 0.02),
            try Self.makeScrollEvent(dx: -18, dy: 0, phase: .changed, timestamp: t1 - 0.01),
            try Self.makeScrollEvent(dx: 0, dy: 0, phase: .ended, timestamp: t1),
            try Self.makeScrollEvent(dx: -12, dy: 0, momentumPhase: .begin, timestamp: t1 + 0.01),
        ]
        for event in interruptedHorizontal { inner.scrollWheel(with: event) }
        #expect(outer.phases.isEmpty)
        #expect(outer.momentumPhases.isEmpty)

        let extAfterInterrupted = [
            try Self.makeScrollEvent(dx: 0, dy: -24, momentumPhase: .continuous, timestamp: t1 + 1.0),
            try Self.makeScrollEvent(dx: 0, dy: 0, momentumPhase: .end, timestamp: t1 + 1.02),
        ]
        for event in extAfterInterrupted { inner.scrollWheel(with: event) }
        #expect(outer.momentumPhases == [.changed, .ended])
        #expect(outer.momentumDeltasY == [-24, 0])

        // 3) 正常紧随其后的横向惯性（ended 后 0.02s 内紧接 momentum.begin -> continuous -> end）仍锁定给内层不回退。
        outer.phases.removeAll()
        outer.momentumPhases.removeAll()
        outer.momentumDeltasY.removeAll()
        let t2: TimeInterval = 300.0
        let normalHorizontalWithMomentum = [
            try Self.makeScrollEvent(dx: 0, dy: 0, phase: .mayBegin, timestamp: t2 - 0.03),
            try Self.makeScrollEvent(dx: 0, dy: 0, phase: .began, timestamp: t2 - 0.02),
            try Self.makeScrollEvent(dx: -18, dy: 0, phase: .changed, timestamp: t2 - 0.01),
            try Self.makeScrollEvent(dx: 0, dy: 0, phase: .ended, timestamp: t2),
            try Self.makeScrollEvent(dx: -10, dy: 0, momentumPhase: .begin, timestamp: t2 + 0.01),
            try Self.makeScrollEvent(dx: -4, dy: -6, momentumPhase: .continuous, timestamp: t2 + 0.02),
            try Self.makeScrollEvent(dx: 0, dy: 0, momentumPhase: .end, timestamp: t2 + 0.04),
        ]
        for event in normalHorizontalWithMomentum { inner.scrollWheel(with: event) }
        #expect(outer.phases.isEmpty)
        #expect(outer.momentumPhases.isEmpty)
    }

    @Test func embeddedFallbackScrollViewIgnoresStaleTouchAndMomentumWhenExternalVerticalMomentumEnters() throws {
        final class OuterScrollProbe: NSScrollView {
            var phases: [NSEvent.Phase] = []
            var momentumPhases: [NSEvent.Phase] = []
            var momentumDeltasY: [CGFloat] = []
            override func scrollWheel(with event: NSEvent) {
                if !event.phase.isEmpty { phases.append(event.phase) }
                if !event.momentumPhase.isEmpty {
                    momentumPhases.append(event.momentumPhase)
                    momentumDeltasY.append(event.scrollingDeltaY)
                }
            }
        }
        let outer = OuterScrollProbe(frame: NSRect(x: 0, y: 0, width: 400, height: 300))
        let fallback = EmbeddedFallbackScrollView(frame: NSRect(x: 0, y: 0, width: 300, height: 100))
        fallback.borderType = .noBorder
        fallback.documentView = NSView(frame: NSRect(x: 0, y: 0, width: 300, height: 400))
        outer.addSubview(fallback)
        fallback.contentView.scroll(to: CGPoint(x: 0, y: 60))

        // 1) 回退框内无惯性慢滑结束后，1.0s 后外部垂直惯性滑入，必须全部透传给外层。
        let t0: TimeInterval = 400.0
        let slowInner = [
            try Self.makeScrollEvent(dx: 0, dy: 0, phase: .mayBegin, timestamp: t0 - 0.03),
            try Self.makeScrollEvent(dx: 0, dy: 0, phase: .began, timestamp: t0 - 0.02),
            try Self.makeScrollEvent(dx: 0, dy: -16, phase: .changed, timestamp: t0 - 0.01),
            try Self.makeScrollEvent(dx: 0, dy: 0, phase: .ended, timestamp: t0),
        ]
        for event in slowInner { fallback.scrollWheel(with: event) }
        #expect(outer.phases.isEmpty)
        #expect(outer.momentumPhases.isEmpty)

        let extAfterSlow = [
            try Self.makeScrollEvent(dx: 0, dy: -24, momentumPhase: .continuous, timestamp: t0 + 1.0),
            try Self.makeScrollEvent(dx: 0, dy: 0, momentumPhase: .end, timestamp: t0 + 1.02),
        ]
        for event in extAfterSlow { fallback.scrollWheel(with: event) }
        #expect(outer.momentumPhases == [.changed, .ended])
        #expect(outer.momentumDeltasY == [-24, 0])

        // 2) 回退框内惯性在 momentum.begin 后中断（漏收 end），1.0s 后外部垂直惯性滑入，同样全部透传给外层。
        outer.phases.removeAll()
        outer.momentumPhases.removeAll()
        outer.momentumDeltasY.removeAll()
        let t1: TimeInterval = 500.0
        let interruptedInner = [
            try Self.makeScrollEvent(dx: 0, dy: 0, phase: .mayBegin, timestamp: t1 - 0.03),
            try Self.makeScrollEvent(dx: 0, dy: 0, phase: .began, timestamp: t1 - 0.02),
            try Self.makeScrollEvent(dx: 0, dy: -16, phase: .changed, timestamp: t1 - 0.01),
            try Self.makeScrollEvent(dx: 0, dy: 0, phase: .ended, timestamp: t1),
            try Self.makeScrollEvent(dx: 0, dy: -10, momentumPhase: .begin, timestamp: t1 + 0.01),
        ]
        for event in interruptedInner { fallback.scrollWheel(with: event) }
        #expect(outer.phases.isEmpty)
        #expect(outer.momentumPhases.isEmpty)

        let extAfterInterrupted = [
            try Self.makeScrollEvent(dx: 0, dy: -24, momentumPhase: .continuous, timestamp: t1 + 1.0),
            try Self.makeScrollEvent(dx: 0, dy: 0, momentumPhase: .end, timestamp: t1 + 1.02),
        ]
        for event in extAfterInterrupted { fallback.scrollWheel(with: event) }
        #expect(outer.momentumPhases == [.changed, .ended])
        #expect(outer.momentumDeltasY == [-24, 0])

        // 3) 正常紧随其后的内部惯性（0.02s 内紧接）仍归内层处理。
        outer.phases.removeAll()
        outer.momentumPhases.removeAll()
        outer.momentumDeltasY.removeAll()
        let t2: TimeInterval = 600.0
        let normalInnerMomentum = [
            try Self.makeScrollEvent(dx: 0, dy: 0, phase: .mayBegin, timestamp: t2 - 0.03),
            try Self.makeScrollEvent(dx: 0, dy: 0, phase: .began, timestamp: t2 - 0.02),
            try Self.makeScrollEvent(dx: 0, dy: -16, phase: .changed, timestamp: t2 - 0.01),
            try Self.makeScrollEvent(dx: 0, dy: 0, phase: .ended, timestamp: t2),
            try Self.makeScrollEvent(dx: 0, dy: -10, momentumPhase: .begin, timestamp: t2 + 0.01),
            try Self.makeScrollEvent(dx: 0, dy: -6, momentumPhase: .continuous, timestamp: t2 + 0.02),
            try Self.makeScrollEvent(dx: 0, dy: 0, momentumPhase: .end, timestamp: t2 + 0.04),
        ]
        for event in normalInnerMomentum { fallback.scrollWheel(with: event) }
        #expect(outer.phases.isEmpty)
        #expect(outer.momentumPhases.isEmpty)
    }

    @Test func editingAndReadingTablesScrollOuterDocumentAndKeepWideHorizontalScroll() async throws {
        let filler = (0..<28).map { "## Section \($0)\n\nParagraph text for scroll range verification \($0).\n\n" }.joined()
        let narrowTable = "| Name | Value |\n| --- | --- |\n| Alpha | 1 |\n| Beta | 2 |\n"
        let wideHeader = (1...10).map { "ColumnLongHeader\($0)" }.joined(separator: " | ")
        let wideSep = (1...10).map { _ in "---" }.joined(separator: " | ")
        let wideRow = (1...10).map { "UnbreakableLongToken\($0)XYZ" }.joined(separator: " | ")
        let wideTable = "| \(wideHeader) |\n| \(wideSep) |\n| \(wideRow) |\n"

        // --- ① 非溢出表格（编辑态）：不创建多余内层 NSScrollView，触控板相位与传统滚轮真正滚动外层 DiagramScrollView ---
        let editingNarrow = try EditingTests.Fixture("# Top\n\n\(narrowTable)\n\(filler)")
        try await editingNarrow.ready()
        editingNarrow.view.setSelectedRange(NSRange(location: editingNarrow.view.sourceUTF16Length, length: 0))
        editingNarrow.coordinator.mediaSelectionChanged()
        editingNarrow.layoutHost()
        let editNarrowMedia = try #require(editingNarrow.view.mediaViews.first)
        #expect(editNarrowMedia.inspectionTableScrollView == nil)
        let editNarrowCanvas = try #require(editNarrowMedia.tableCanvasView)
        #expect(editNarrowCanvas.superview === editNarrowMedia)

        editingNarrow.scroll.contentView.scroll(to: CGPoint(x: 0, y: 120))
        editingNarrow.scroll.reflectScrolledClipView(editingNarrow.scroll.contentView)
        let beforeEditNarrowY = editingNarrow.scroll.contentView.bounds.origin.y
        editNarrowCanvas.scrollWheel(with: try Self.makeScrollEvent(dx: 0, dy: 0, phase: .mayBegin, continuous: false))
        editNarrowCanvas.scrollWheel(with: try Self.makeScrollEvent(dx: 0, dy: 0, phase: .began, continuous: false))
        editNarrowCanvas.scrollWheel(with: try Self.makeScrollEvent(dx: 0, dy: -4, phase: .changed, continuous: false))
        editNarrowCanvas.scrollWheel(with: try Self.makeScrollEvent(dx: 0, dy: 0, phase: .ended, continuous: false))
        let afterEditNarrowPhasedY = editingNarrow.scroll.contentView.bounds.origin.y
        #expect(afterEditNarrowPhasedY > beforeEditNarrowY + 10)

        editNarrowCanvas.scrollWheel(with: try Self.makeScrollEvent(dx: 0, dy: -4, continuous: false))
        #expect(editingNarrow.scroll.contentView.bounds.origin.y > afterEditNarrowPhasedY + 10)
        await editingNarrow.close()

        // --- ② 宽表格（编辑态）：真实 DiagramTextView + MediaView 树中触控板/传统滚轮滚动外层，横向与抵边均正常 ---
        let source = "# Top\n\n\(narrowTable)\n\(wideTable)\n\(filler)"
        let editing = try EditingTests.Fixture(source)
        try await editing.ready()
        editing.view.setSelectedRange(NSRange(location: editing.view.sourceUTF16Length, length: 0))
        editing.coordinator.mediaSelectionChanged()
        editing.layoutHost()
        try #require(editing.view.mediaViews.count == 2)

        let editWideMedia = editing.view.mediaViews[1]
        let editWideScroll = try #require(editWideMedia.inspectionTableScrollView)
        let editWideCanvas = try #require(editWideMedia.tableCanvasView)
        #expect(editWideScroll.verticalScrollElasticity == .none)
        #expect(editWideScroll.borderType == .noBorder)
        #expect(editWideCanvas.bounds.width > editWideScroll.contentView.bounds.width + 0.5)
        #expect(editWideCanvas.bounds.height <= editWideScroll.contentView.bounds.height + 0.5)

        editing.scroll.contentView.scroll(to: CGPoint(x: 0, y: 120))
        editing.scroll.reflectScrolledClipView(editing.scroll.contentView)
        editWideScroll.contentView.scroll(to: .zero)
        let beforeEditWideY = editing.scroll.contentView.bounds.origin.y
        // 含零增量 mayBegin/began + 起手微斜帧 + 垂直主导 changed + ended + momentum 全周期真正滚动外层 DiagramScrollView。
        editWideCanvas.scrollWheel(with: try Self.makeScrollEvent(dx: 0, dy: 0, phase: .mayBegin, continuous: false))
        editWideCanvas.scrollWheel(with: try Self.makeScrollEvent(dx: -1, dy: 0, phase: .began, continuous: false))
        editWideCanvas.scrollWheel(with: try Self.makeScrollEvent(dx: 0, dy: -5, phase: .changed, continuous: false))
        editWideCanvas.scrollWheel(with: try Self.makeScrollEvent(dx: 0, dy: 0, phase: .ended, continuous: false))
        editWideCanvas.scrollWheel(with: try Self.makeScrollEvent(dx: 0, dy: -3, momentumPhase: .begin, continuous: false))
        editWideCanvas.scrollWheel(with: try Self.makeScrollEvent(dx: 0, dy: 0, momentumPhase: .end, continuous: false))
        let afterEditWideTrackpadY = editing.scroll.contentView.bounds.origin.y
        #expect(afterEditWideTrackpadY > beforeEditWideY + 10)

        // ⑤ 传统非精确鼠标滚轮在宽表格上同样真正滚动外层 DiagramScrollView。
        let mouseWheel = try Self.makeScrollEvent(dx: 0, dy: -4, continuous: false)
        #expect(!mouseWheel.hasPreciseScrollingDeltas)
        editWideCanvas.scrollWheel(with: mouseWheel)
        #expect(editing.scroll.contentView.bounds.origin.y > afterEditWideTrackpadY + 10)

        // ④ 宽表格横向滚动仍正常（含 Shift+滚轮横向滚动），且横向抵边时不阻断外层垂直滚动。
        editWideScroll.contentView.scroll(to: .zero)
        editWideCanvas.scrollWheel(with: try Self.makeScrollEvent(dx: 0, dy: -5, continuous: false, shift: true))
        try await Task.sleep(for: .milliseconds(50))
        #expect(editWideScroll.contentView.bounds.origin.x > 10)

        editWideScroll.contentView.scroll(to: .zero)
        let beforeEdgeY = editing.scroll.contentView.bounds.origin.y
        editWideCanvas.scrollWheel(with: try Self.makeScrollEvent(dx: 6, dy: -3, continuous: false))
        #expect(editing.scroll.contentView.bounds.origin.y > beforeEdgeY + 5)

        // legacy 滚动条风格下宽表格内层内容高度同样不产生垂直溢出。
        editing.scroll.scrollerStyle = .legacy
        NotificationCenter.default.post(name: NSScroller.preferredScrollerStyleDidChangeNotification, object: nil)
        try await editing.ready()
        editing.view.setSelectedRange(NSRange(location: editing.view.sourceUTF16Length, length: 0))
        editing.coordinator.mediaSelectionChanged()
        editing.layoutHost()
        let legacyWideMedia = try #require(editing.view.mediaViews.last)
        let legacyWideScroll = try #require(legacyWideMedia.inspectionTableScrollView)
        let legacyWideCanvas = try #require(legacyWideMedia.tableCanvasView)
        legacyWideScroll.layoutSubtreeIfNeeded()
        #expect(legacyWideScroll.scrollerStyle == .legacy)
        #expect(legacyWideCanvas.bounds.height <= legacyWideScroll.contentView.bounds.height + 0.5)
        await editing.close()

        // --- 阅读模式 ---
        let reading = try ReadingTests.Fixture(source)
        try await reading.start(mathService: Self.mathService())
        reading.editing.layoutHost()
        try #require(reading.view.mediaViews.count == 2)
        let readWideMedia = reading.view.mediaViews[1]
        let readWideScroll = try #require(readWideMedia.inspectionTableScrollView)
        let readWideCanvas = try #require(readWideMedia.tableCanvasView)

        reading.editing.scroll.contentView.scroll(to: CGPoint(x: 0, y: 120))
        reading.editing.scroll.reflectScrolledClipView(reading.editing.scroll.contentView)
        let beforeReadY = reading.editing.scroll.contentView.bounds.origin.y
        readWideCanvas.scrollWheel(with: try Self.makeScrollEvent(dx: 0, dy: 0, phase: .mayBegin, continuous: false))
        readWideCanvas.scrollWheel(with: try Self.makeScrollEvent(dx: 0, dy: 0, phase: .began, continuous: false))
        readWideCanvas.scrollWheel(with: try Self.makeScrollEvent(dx: 0, dy: -5, phase: .changed, continuous: false))
        readWideCanvas.scrollWheel(with: try Self.makeScrollEvent(dx: 0, dy: 0, phase: .ended, continuous: false))
        readWideCanvas.scrollWheel(with: try Self.makeScrollEvent(dx: 0, dy: -3, momentumPhase: .begin, continuous: false))
        readWideCanvas.scrollWheel(with: try Self.makeScrollEvent(dx: 0, dy: 0, momentumPhase: .end, continuous: false))
        let afterReadTrackpadY = reading.editing.scroll.contentView.bounds.origin.y
        #expect(afterReadTrackpadY > beforeReadY + 10)

        readWideCanvas.scrollWheel(with: try Self.makeScrollEvent(dx: 0, dy: -4, continuous: false))
        #expect(reading.editing.scroll.contentView.bounds.origin.y > afterReadTrackpadY + 10)

        readWideScroll.contentView.scroll(to: .zero)
        readWideCanvas.scrollWheel(with: try Self.makeScrollEvent(dx: 0, dy: -5, continuous: false, shift: true))
        try await Task.sleep(for: .milliseconds(50))
        #expect(readWideScroll.contentView.bounds.origin.x > 10)
        await reading.close()
    }

    @Test func embeddedCardTableMathAndDiagramScrollOuterDocument() async throws {
        let wideHeader = (1...8).map { "EmbeddedHeader\($0)" }.joined(separator: " | ")
        let wideSep = (1...8).map { _ in "---" }.joined(separator: " | ")
        let wideRow = (1...8).map { "EmbeddedWideToken\($0)ABC" }.joined(separator: " | ")
        let childNote = "# Embedded\n\n| \(wideHeader) |\n| \(wideSep) |\n| \(wideRow) |\n"
        let wideMathBody = (1...18).map { "a_{\($0)} + b_{\($0)}" }.joined(separator: " + ")
        let wideInlineMath = "Inline wide $" + wideMathBody + "$ tail"
        let wideMath = "$$" + wideMathBody + "$$"
        let filler = (0..<24).map { "## Tail \($0)\n\nScrollable body content \($0).\n\n" }.joined()
        let hostNote = "# Host\n\n![[child]]\n\n\(wideInlineMath)\n\n\(wideMath)\n\n```mermaid\nflowchart LR\n  A --> B\n```\n\n\(filler)"

        let reading = try ReadingTests.Fixture(hostNote)
        try childNote.write(to: reading.editing.vault.appendingPathComponent("child.md"), atomically: true, encoding: .utf8)
        let handle = try reading.editing.core.openVault(path: reading.editing.vault.path)
        handle.updateSearchIndex(upserted: ["note.md", "child.md"], removed: [])
        defer { handle.close() }

        try await reading.start(mathService: Self.mathService(), knowledgeHandle: handle)
        let embedMedia = try #require(reading.view.mediaViews.first)
        for _ in 0..<250 {
            reading.editing.layoutHost()
            if let card = embedMedia.inspectionEmbeddedCard,
               let nestedText = card.inspectionReadingView?.inspectionTextView,
               let nestedTable = nestedText.mediaViews.first?.tableCanvasView,
               nestedTable.window != nil {
                break
            }
            try await Task.sleep(for: .milliseconds(10))
        }
        let card = try #require(embedMedia.inspectionEmbeddedCard)
        let nestedText = try #require(card.inspectionReadingView?.inspectionTextView)
        let nestedTableMedia = try #require(nestedText.mediaViews.first)
        let nestedTableCanvas = try #require(nestedTableMedia.tableCanvasView)

        // 1) 嵌入卡片内嵌套宽表格的垂直滚轮必须一路送达最外层 DiagramScrollView。
        reading.editing.scroll.contentView.scroll(to: CGPoint(x: 0, y: 100))
        reading.editing.scroll.reflectScrolledClipView(reading.editing.scroll.contentView)
        let beforeEmbedY = reading.editing.scroll.contentView.bounds.origin.y
        nestedTableCanvas.scrollWheel(with: try Self.makeScrollEvent(dx: 0, dy: -4, continuous: false))
        #expect(reading.editing.scroll.contentView.bounds.origin.y > beforeEmbedY + 10)

        // 2) 宽行内公式、宽块级公式与 Mermaid 图表的垂直滚轮同样滚动外层 DiagramScrollView。
        let inlineMathView = try #require(reading.view.inlineMathViews.first { $0.attachment.wide })
        #expect(inlineMathView.scroll.verticalScrollElasticity == .none)
        let inlineMathDoc = try #require(inlineMathView.scroll.documentView)
        let beforeInlineMathY = reading.editing.scroll.contentView.bounds.origin.y
        inlineMathDoc.scrollWheel(with: try Self.makeScrollEvent(dx: 0, dy: -4, continuous: false))
        #expect(reading.editing.scroll.contentView.bounds.origin.y > beforeInlineMathY + 10)

        let mathView = try #require(reading.view.mathViews.first)
        #expect(mathView.scroll.verticalScrollElasticity == .none)
        let mathDoc = try #require(mathView.scroll.documentView)
        let beforeMathY = reading.editing.scroll.contentView.bounds.origin.y
        mathDoc.scrollWheel(with: try Self.makeScrollEvent(dx: 0, dy: -4, continuous: false))
        #expect(reading.editing.scroll.contentView.bounds.origin.y > beforeMathY + 10)

        let diagramView = try #require(reading.view.diagramViews.values.first)
        let beforeDiagramY = reading.editing.scroll.contentView.bounds.origin.y
        diagramView.scrollWheel(with: try Self.makeScrollEvent(dx: 0, dy: -4, continuous: false))
        #expect(reading.editing.scroll.contentView.bounds.origin.y > beforeDiagramY + 10)
        await reading.close()
    }

    // MARK: 3.5 嵌入缓存复用、身份防碰撞与滚动锚定

    @Test func embedRendererCachesReusesAndSeparatesHeadingIdentities() async throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        let vault = dir.appendingPathComponent("vault")
        try FileManager.default.createDirectory(at: vault, withIntermediateDirectories: true)
        let child = """
        # One
        ```mermaid
        flowchart LR
          A --> B
        ```

        # Two
        ```mermaid
        flowchart LR
          C --> D
        ```
        """
        try "# Host\n".write(to: vault.appendingPathComponent("host.md"), atomically: true, encoding: .utf8)
        try child.write(to: vault.appendingPathComponent("child.md"), atomically: true, encoding: .utf8)
        let core = try WorkspaceCore.inDirectories(config: dir.appendingPathComponent("config").path,
                                                   cache: dir.appendingPathComponent("cache").path)
        let handle = try core.openVault(path: vault.path)
        handle.updateSearchIndex(upserted: ["host.md", "child.md"], removed: [])
        defer { handle.close(); try? FileManager.default.removeItem(at: dir) }

        let renderer = EmbedRenderer()
        let service = DiagramService()
        let req1 = EmbedRequest(source: "host.md", target: "child", heading: "One", alias: nil,
                                ancestors: ["host.md"], depth: 0, handle: handle, vault: vault.path,
                                width: 500, size: 15, dark: false, service: service, mathService: Self.mathService(),
                                knowledgeVersion: 1)
        let req2 = EmbedRequest(source: "host.md", target: "child", heading: "Two", alias: nil,
                                ancestors: ["host.md"], depth: 0, handle: handle, vault: vault.path,
                                width: 500, size: 15, dark: false, service: service, mathService: Self.mathService(),
                                knowledgeVersion: 1)
        let p1 = try #require(await renderer.prepare(req1))
        let p1Again = try #require(await renderer.prepare(req1))
        let p2 = try #require(await renderer.prepare(req2))
        #expect(await renderer.cacheHitCount == 1)
        #expect(p1.diagrams.first?.documentIdentity == p1Again.diagrams.first?.documentIdentity)
        #expect(p1.diagrams.first?.documentIdentity != p2.diagrams.first?.documentIdentity)

        var req1Updated = req1
        req1Updated.knowledgeVersion = 2
        _ = await renderer.prepare(req1Updated)
        #expect(await renderer.cacheHitCount == 1)
    }

    // MARK: 3.6 大纲随滚动高亮当前小节

    @Test func outlineActiveHeadingTracksScrollAndEditingCaret() async throws {
        let source = (0..<30).map { "## Section \($0)\n\nParagraph text for section \($0).\n\n" }.joined()
        let fixture = try ReadingTests.Fixture(source)
        try await fixture.start()
        for _ in 0..<300 where fixture.document.outlineRevision != fixture.document.revision {
            try await Task.sleep(for: .milliseconds(10))
        }
        try #require(fixture.document.headings.count == 30)
        let target = fixture.document.headings[15]
        let displayPos = fixture.coordinator.displayPosition(source: Int(target.start))
        let targetRect = fixture.coordinator.rect(at: displayPos)
        fixture.editing.scroll.contentView.scroll(to: CGPoint(x: 0, y: max(0, targetRect.minY)))
        fixture.editing.scroll.reflectScrolledClipView(fixture.editing.scroll.contentView)
        fixture.view.layoutSubtreeIfNeeded()
        fixture.coordinator.syncActiveHeading()
        #expect(fixture.document.activeHeadingStart == Int(target.start))
        await fixture.close()

        let editing = try EditingTests.Fixture(source)
        try await editing.ready()
        for _ in 0..<300 where editing.document.outlineRevision != editing.document.revision {
            try await Task.sleep(for: .milliseconds(10))
        }
        let editTarget = editing.document.headings[10]
        editing.view.setSelectedRange(NSRange(location: Int(editTarget.start) + 4, length: 0))
        editing.coordinator.mediaSelectionChanged()
        #expect(editing.document.activeHeadingStart == Int(editTarget.start))
        await editing.close()
    }

    // MARK: 3.7 阅读视图 ⌘F 搜索公式内容

    @Test func readingViewFindMatchesInlineAndBlockFormulaLatex() async throws {
        let source = "Intro text with $\\alpha + \\beta$ and $E=mc^2$.\n\n$$\\sum_{i=1}^n i^2$$\n\nEnding text.\n"
        let fixture = try ReadingTests.Fixture(source)
        try await fixture.start(mathService: Self.mathService())
        let finder = fixture.view.ensureReadingFinder()
        let alphaMatches = finder.matches(for: "\\alpha")
        #expect(alphaMatches.count == 1 && alphaMatches[0].isFormula)
        let emcMatches = finder.matches(for: "E=mc^2")
        #expect(emcMatches.count == 1 && emcMatches[0].isFormula)
        let sumMatches = finder.matches(for: "\\sum_{i=1}^n")
        #expect(sumMatches.count == 1 && sumMatches[0].isFormula)
        let rects = finder.rects(forCharacterRange: sumMatches[0].virtualRange)
        #expect(rects?.isEmpty == false)
        finder.scrollRangeToVisible(sumMatches[0].virtualRange)
        await fixture.close()
    }

    // MARK: 3.8 小接缝验证（快捷键、topHit、表格双链、NFC/NFD、行内注释双空格、pendingSends）

    @Test func tableCellsSupportWikilinksBrokenLinksAndVoiceOverFormulaCells() async throws {
        let source = "| Note | Formula |\n| --- | --- |\n| [[Target]] and [[Missing]] #tag1 | $x^2 + y^2$ |\n"
        let fixture = try ReadingTests.Fixture(source)
        let targetURL = fixture.editing.vault.appendingPathComponent("Target.md")
        try "# Target\n".write(to: targetURL, atomically: true, encoding: .utf8)
        let handle = try fixture.editing.core.openVault(path: fixture.editing.vault.path)
        handle.updateSearchIndex(upserted: ["note.md", "Target.md"], removed: [])
        defer { handle.close() }

        try await fixture.start(mathService: Self.mathService(), knowledgeHandle: handle)
        let media = try #require(fixture.view.mediaViews.first)
        let cells = media.tableInspectionCells
        #expect(cells.count == 4)
        let links = try #require(cells[2]["links"] as? [[String: Any]])
        #expect(links.count == 2)
        #expect(links[0]["target"] as? String == "Target" && links[0]["broken"] as? Bool == false)
        #expect(links[1]["target"] as? String == "Missing" && links[1]["broken"] as? Bool == true)

        let canvas = try #require(media.tableCanvasView)
        let axCells = (canvas.accessibilityChildren() ?? []).compactMap { $0 as? NSAccessibilityElement }
        #expect(axCells.count == 4)
        let formulaLabel = axCells[3].accessibilityLabel() ?? ""
        #expect(formulaLabel.contains("x^2 + y^2"))
        await fixture.close()
    }

    @Test func localImageCacheSupportsNfcNfdEquivalenceInsideVaultOnly() async throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        let vault = dir.appendingPathComponent("vault")
        try FileManager.default.createDirectory(at: vault, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let nfdName = "cafe\u{0301}.png"
        let nfcName = "caf\u{00E9}.png"
        let nfdURL = vault.appendingPathComponent(nfdName)
        try MediaTests.writeImage(nfdURL, width: 64, height: 32)
        let cache = LocalImageCache()
        let nfcPath = vault.appendingPathComponent(nfcName).path
        let decoded = await cache.decode(nfcPath, vault: vault.path)
        #expect(decoded != nil)
        #expect(await cache.decode(nfcPath, vault: vault.path + "-other") == nil)
    }

    @Test func inlineCommentFoldsDoubleSpaceAndNoPrivateUseCharacterLeaks() async throws {
        let source = "---\ntitle: Demo\n---\n\nfoo %%hidden%% bar\n"
        let fixture = try ReadingTests.Fixture(source)
        try await fixture.start()
        #expect(fixture.view.string.contains("foo bar"))
        #expect(!fixture.view.string.contains("foo  bar"))
        #expect(!fixture.view.string.contains("\u{e000}"))
        fixture.view.setSelectedRange(NSRange(location: 0, length: fixture.view.sourceUTF16Length))
        let plain = try #require(fixture.view.selectionPlainText())
        #expect(!plain.contains("\u{e000}"))
        await fixture.close()
    }

    @Test func inlineCommentFoldPreservesInlineMathOffsetsAndFinderMatches() async throws {
        let source = "foo %%hidden%% bar $x^2$\n\na %%c1%% b $y^2$ c <!-- c2 --> d $z^3$ end\n"
        let fixture = try ReadingTests.Fixture(source)
        try await fixture.start(mathService: Self.mathService())
        let display = fixture.view.string as NSString
        #expect(!fixture.view.string.contains("foo  bar"))
        #expect(!fixture.view.string.contains("a  b"))
        #expect(!fixture.view.string.contains("c  d"))
        #expect(fixture.view.inlineMath.count == 3)

        var matchedLatex: [String] = []
        for (location, attachment) in fixture.view.inlineMath.sorted(by: { $0.key < $1.key }) {
            let range = attachment.item.range
            #expect(range.location == location)
            #expect(range.length == 1)
            #expect(NSMaxRange(range) <= display.length)
            #expect(display.character(at: range.location) == 0xFFFC)
            matchedLatex.append(attachment.item.prepared.block.latex)
        }
        #expect(matchedLatex == ["x^2", "y^2", "z^3"])

        let finder = fixture.view.ensureReadingFinder()
        for query in ["x^2", "y^2", "z^3"] {
            let hits = finder.matches(for: query)
            #expect(hits.count == 1)
            let hit = try #require(hits.first)
            #expect(hit.isFormula)
            #expect(hit.realRange.length == 1)
            #expect(NSMaxRange(hit.realRange) <= display.length)
            #expect(display.character(at: hit.realRange.location) == 0xFFFC)
        }
        await fixture.close()
    }

    @Test func embedAsyncHeightGrowthPreservesScrollAnchorBelowEmbed() async throws {
        let body = (0..<24).map { "## Section \($0)\n\nParagraph text for section \($0) with enough length to occupy vertical space.\n\n" }.joined()
        let source = "![[child]]\n\n" + body
        let fixture = try ReadingTests.Fixture(source)
        try "# Child\n\nEmbedded body paragraph.\n".write(
            to: fixture.editing.vault.appendingPathComponent("child.md"),
            atomically: true, encoding: .utf8
        )
        let handle = try fixture.editing.core.openVault(path: fixture.editing.vault.path)
        handle.updateSearchIndex(upserted: ["note.md", "child.md"], removed: [])
        defer { handle.close() }

        try await fixture.start(mathService: Self.mathService(), knowledgeHandle: handle)
        let media = try #require(fixture.view.mediaViews.first)
        // 等待嵌入卡片完成初次异步加载，确保后续滚动测试不受初始装载竞态干扰。
        for _ in 0..<200 where media.inspectionEmbeddedCard == nil || media.preferredSize.height <= 48 {
            try await Task.sleep(for: .milliseconds(10))
        }
        try #require(media.inspectionEmbeddedCard != nil)
        for _ in 0..<200 where fixture.document.outlineRevision != fixture.document.revision {
            try await Task.sleep(for: .milliseconds(10))
        }
        try #require(fixture.document.headings.count == 24)

        let targetHeading = fixture.document.headings[12]
        let displayPos = fixture.coordinator.displayPosition(source: Int(targetHeading.start))
        if let manager = fixture.view.textLayoutManager,
           let content = manager.textContentManager,
           let endLoc = content.location(content.documentRange.location, offsetBy: displayPos),
           let prefixRange = NSTextRange(location: content.documentRange.location, end: endLoc) {
            manager.ensureLayout(for: prefixRange)
        }
        let targetRect = fixture.coordinator.rect(at: displayPos)
        fixture.editing.scroll.contentView.scroll(to: CGPoint(x: 0, y: max(0, targetRect.minY)))
        fixture.editing.scroll.reflectScrolledClipView(fixture.editing.scroll.contentView)
        fixture.view.layoutSubtreeIfNeeded()

        let beforeVisibleMinY = fixture.view.visibleRect.minY
        let beforeAnchor = try #require(fixture.coordinator.visibleAnchor())
        let beforeAnchorPos = fixture.coordinator.displayPosition(source: beforeAnchor.source)
        let beforeOffset = fixture.coordinator.rect(at: beforeAnchorPos).minY - beforeVisibleMinY

        let oldHeight = media.preferredSize.height
        let growth: CGFloat = 240
        media.simulateEmbedHeightGrowthForTesting(oldHeight + growth)
        fixture.view.layoutSubtreeIfNeeded()

        let afterVisibleMinY = fixture.view.visibleRect.minY
        let afterAnchor = try #require(fixture.coordinator.visibleAnchor())
        let afterOffset = fixture.coordinator.rect(at: beforeAnchorPos).minY - afterVisibleMinY
        #expect(abs(media.preferredSize.height - (oldHeight + growth)) <= 0.5)
        #expect(afterAnchor.id == beforeAnchor.id)
        #expect(abs(afterOffset - beforeOffset) <= 1.0)
        await fixture.close()
    }

    @Test func tableMediaViewRejectsReuseWhenAppearanceOrContrastChanges() async throws {
        let source = "| A | B |\n| --- | --- |\n| 1 | 2 |\n"
        let fixture = try ReadingTests.Fixture(source)
        try await fixture.start(mathService: Self.mathService())
        let media = try #require(fixture.view.mediaViews.first)
        let prepared = media.prepared
        let width = media.renderWidth
        let size = media.renderSize
        let vault = media.vault
        let version = media.knowledgeVersion
        let dark = media.renderDark
        let contrast = media.renderIncreasedContrast

        #expect(media.canReuse(for: prepared, width: width, size: size, vault: vault,
                               knowledgeVersion: version, dark: dark, increasedContrast: contrast))
        #expect(!media.canReuse(for: prepared, width: width, size: size, vault: vault,
                                knowledgeVersion: version, dark: !dark, increasedContrast: contrast))
        #expect(!media.canReuse(for: prepared, width: width, size: size, vault: vault,
                                knowledgeVersion: version, dark: dark, increasedContrast: !contrast))
        await fixture.close()
    }

    @Test func terminalSessionClearsPendingSendsOnVaultSwitchAndStop() async {
        let session = TerminalSession()
        session.setInitialRoot("/tmp/vault-a")
        #expect(session.sendText("old-vault-payload", bracketedPaste: false))
        #expect(session.inspectionPendingSendCount == 1)
        await session.setRootAndWait("/tmp/vault-b")
        #expect(session.inspectionPendingSendCount == 0)
        #expect(session.sendText("second-payload", bracketedPaste: false))
        #expect(session.inspectionPendingSendCount == 1)
        await session.stopAndWait()
        #expect(session.inspectionPendingSendCount == 0)
    }

    @Test func preparedSceneTopHitPrefersNonContainerNode() throws {
        let id = DiagramIdentity(document: "d", block: 1, revision: 1, dark: false, fontGeneration: 0, requestGeneration: 0)
        let containerRect = SceneRect(x: 0, y: 0, width: 200, height: 200)
        let nodeRect = SceneRect(x: 40, y: 40, width: 80, height: 40)
        let sceneData = SceneData(
            schemaVersion: 2, identity: id,
            previous: nil,
            graphMetrics: nil, width: 200, height: 200,
            primitives: [
                .graphShape(rect: containerRect, shape: "Container", outline: [], details: [],
                            fill: SceneColor(r: 0, g: 0, b: 0, a: 0), stroke: SceneColor(r: 0, g: 0, b: 0, a: 1), strokeWidth: 1)
            ],
            hitRegions: [
                SceneHit(nodeId: "sub", label: "Sub", prefix: nil, rect: containerRect,
                         canCollapse: true, collapsed: false, sourceStart: 0, sourceEnd: 5, linkTarget: nil, linkHeading: nil),
                SceneHit(nodeId: "n1", label: "Node", prefix: nil, rect: nodeRect,
                         canCollapse: false, collapsed: false, sourceStart: 6, sourceEnd: 10, linkTarget: nil, linkHeading: nil),
            ],
            wireBytes: 0, layoutMs: 0, semanticJson: "{}", diagramKind: "flowchart"
        )
        let prepared = PreparedScene(scene: try DiagramScene(sceneData))
        #expect(prepared.topHit(at: CGPoint(x: 60, y: 60))?.nodeId == "n1")
        #expect(prepared.topHit(at: CGPoint(x: 10, y: 10))?.nodeId == "sub")
        #expect(prepared.topHit(at: CGPoint(x: 10, y: 10), includeContainer: false) == nil)
    }

    // MARK: 3.9 块级公式指针命中

    @Test func blockFormulaAccessibilityHitTestReturnsConsistentElement() async throws {
        let source = "Before\n\n$$a^2 + b^2 = c^2$$\n\nAfter\n"
        let fixture = try ReadingTests.Fixture(source)
        try await fixture.start(mathService: Self.mathService())
        let math = try #require(fixture.view.mathViews.first)
        fixture.view.layoutSubtreeIfNeeded()
        let screenRect = fixture.editing.window.convertToScreen(math.convert(math.bounds, to: nil))
        let center = NSPoint(x: screenRect.midX, y: screenRect.midY)
        let fromTextView = fixture.view.accessibilityHitTest(center) as? NSAccessibilityElement
        let fromBlock = math.accessibilityHitTest(center) as? NSAccessibilityElement
        let fromScroll = math.scroll.accessibilityHitTest(center) as? NSAccessibilityElement
        let fromCanvas = math.scroll.documentView?.accessibilityHitTest(center) as? NSAccessibilityElement
        let element = try #require(fromTextView)
        #expect(fromBlock === element)
        #expect(fromScroll === element)
        #expect(fromCanvas === element)
        #expect(element.accessibilityLabel() == L10n.string("Formula: %@", "a^2 + b^2 = c^2"))
        #expect(!element.accessibilityFrame().isEmpty)
        await fixture.close()
    }

    // MARK: 3.10 FIX-10B 联合盲审清零回归

    @Test func copyMarkdownAfterInlineCommentsPreservesExactSource() async throws {
        let source = "foo %%c1%% bar baz\n\nalpha %%c1%% beta <!-- c2 --> gamma delta\n"
        let fixture = try ReadingTests.Fixture(source)
        try await fixture.start()
        let displayed = fixture.view.string as NSString

        let singleRange1 = displayed.range(of: "b", range: displayed.range(of: "bar"))
        try #require(singleRange1.location != NSNotFound)
        fixture.view.setSelectedRange(singleRange1)
        fixture.coordinator.copyMarkdown()
        #expect(NSPasteboard.general.string(forType: .string) == "b")

        let multiRange1 = displayed.range(of: "bar")
        try #require(multiRange1.location != NSNotFound)
        fixture.view.setSelectedRange(multiRange1)
        fixture.coordinator.copyMarkdown()
        #expect(NSPasteboard.general.string(forType: .string) == "bar")

        let gammaRange = displayed.range(of: "gamma")
        try #require(gammaRange.location != NSNotFound)
        fixture.view.setSelectedRange(NSRange(location: gammaRange.location, length: 1))
        fixture.coordinator.copyMarkdown()
        #expect(NSPasteboard.general.string(forType: .string) == "g")

        fixture.view.setSelectedRange(gammaRange)
        fixture.coordinator.copyMarkdown()
        #expect(NSPasteboard.general.string(forType: .string) == "gamma")
        await fixture.close()
    }

    @Test func readingFinderPublishesSameGenerationSnapshotAfterFormulaUpdate() async throws {
        let fixture = try ReadingTests.Fixture("Intro $\\alpha$ tail\n")
        try await fixture.start(mathService: Self.mathService())
        let finder = fixture.view.ensureReadingFinder()
        #expect(finder.matches(for: "\\alpha").count == 1)

        let updated = "Intro $\\gamma + \\delta$ and\n\n$$\\int_0^1 x\\,dx$$\n\ntail\n"
        let oldLength = (fixture.document.text as NSString).length
        let prevCount = fixture.view.layoutRenderCount
        fixture.document.edited(range: NSRange(location: 0, length: oldLength), replacement: updated)
        fixture.coordinator.refresh(force: true)
        for _ in 0..<200 where fixture.view.layoutRenderCount == prevCount {
            try await Task.sleep(for: .milliseconds(10))
        }

        // 不先在主线程调 matches(for:)，直接从后台线程读取 NSTextFinderClient 快照，验证已同步发布最新同代文本。
        let backgroundSnapshot = await Task.detached { () -> String in
            var effective = NSRange(location: 0, length: 0)
            var boundary: ObjCBool = false
            return finder.string(at: 0, effectiveRange: &effective, endsWithSearchBoundary: &boundary)
        }.value
        #expect(backgroundSnapshot.contains("\\gamma + \\delta"))
        #expect(backgroundSnapshot.contains("\\int_0^1 x\\,dx"))
        #expect(!backgroundSnapshot.contains("\\alpha"))

        let display = fixture.view.string as NSString
        let inlineHits = finder.matches(for: "\\gamma + \\delta")
        #expect(inlineHits.count == 1 && inlineHits[0].isFormula)
        #expect(inlineHits[0].realRange.length == 1)
        #expect(display.character(at: inlineHits[0].realRange.location) == 0xFFFC)

        let blockHits = finder.matches(for: "\\int_0^1")
        #expect(blockHits.count == 1 && blockHits[0].isFormula)
        #expect(NSMaxRange(blockHits[0].realRange) <= display.length)
        await fixture.close()
    }

    @Test func tableCellStyledWikilinkDoesNotShiftSubsequentLinkCursor() async throws {
        let source = "| Links |\n| --- |\n| [[NoteA\\|**bold** text]] and [[NoteB]] |\n"
        let fixture = try ReadingTests.Fixture(source)
        try "# NoteA\n".write(to: fixture.editing.vault.appendingPathComponent("NoteA.md"), atomically: true, encoding: .utf8)
        try "# NoteB\n".write(to: fixture.editing.vault.appendingPathComponent("NoteB.md"), atomically: true, encoding: .utf8)
        let handle = try fixture.editing.core.openVault(path: fixture.editing.vault.path)
        handle.updateSearchIndex(upserted: ["note.md", "NoteA.md", "NoteB.md"], removed: [])
        defer { handle.close() }

        try await fixture.start(mathService: Self.mathService(), knowledgeHandle: handle)
        let media = try #require(fixture.view.mediaViews.first)
        let allLinks = media.inspectionTableCellLinks
        try #require(allLinks.count == 2)
        let bodyLinks = allLinks[1]
        #expect(bodyLinks.count >= 2)
        let noteALinks = bodyLinks.filter { $0.target == "NoteA" }
        let noteBLinks = bodyLinks.filter { $0.target == "NoteB" }
        #expect(!noteALinks.isEmpty)
        #expect(noteBLinks.count == 1)
        #expect(noteALinks.allSatisfy { !$0.broken })
        #expect(noteBLinks.allSatisfy { !$0.broken })
        await fixture.close()
    }

    @Test func embedRendererInvalidateFailedMediaRecoversMissingImage() async throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("hortus-embed-img-\(UUID().uuidString)")
        let vault = dir.appendingPathComponent("vault")
        try FileManager.default.createDirectory(at: vault, withIntermediateDirectories: true)
        try "# Host\n\n![[child]]\n".write(to: vault.appendingPathComponent("host.md"), atomically: true, encoding: .utf8)
        try "# Child\n\n![[recovered.png]]\n".write(to: vault.appendingPathComponent("child.md"), atomically: true, encoding: .utf8)
        let core = try WorkspaceCore.inDirectories(config: dir.appendingPathComponent("config").path,
                                                   cache: dir.appendingPathComponent("cache").path)
        let handle = try core.openVault(path: vault.path)
        handle.updateSearchIndex(upserted: ["host.md", "child.md"], removed: [])
        defer { handle.close(); try? FileManager.default.removeItem(at: dir) }

        let renderer = EmbedRenderer()
        let request = EmbedRequest(source: "host.md", target: "child", heading: nil, alias: nil,
                                   ancestors: ["host.md"], depth: 0, handle: handle, vault: vault.path,
                                   width: 500, size: 15, dark: false, service: DiagramService(),
                                   mathService: Self.mathService(), knowledgeVersion: 1)
        let first = try #require(await renderer.prepare(request))
        #expect(first.media.first?.reason == "image.missing")

        // 外部补齐图片（不改 .md，knowledgeVersion 保持不变），清理失败缓存后重准备应恢复。
        try MediaTests.writeImage(vault.appendingPathComponent("recovered.png"), width: 48, height: 32)
        await LocalImageCache.shared.invalidateFailed()
        await renderer.invalidateFailedMedia()
        let recovered = try #require(await renderer.prepare(request))
        #expect(recovered.media.first?.reason == "")
        #expect(recovered.media.first?.imageSize == CGSize(width: 48, height: 32))
    }

    @Test func selectionPlainTextPreservesBodyPrivateUseCharacter() async throws {
        let source = "---\ntitle: Demo\n---\n\nBody with \u{e000} glyph.\n"
        let fixture = try ReadingTests.Fixture(source)
        try await fixture.start()
        fixture.view.setSelectedRange(NSRange(location: 0, length: fixture.view.sourceUTF16Length))
        let plain = try #require(fixture.view.selectionPlainText())
        #expect(plain.hasPrefix(L10n.string("Properties")))
        #expect(plain.contains("Body with \u{e000} glyph."))
        await fixture.close()

        let noProps = try ReadingTests.Fixture("\u{e000} leading glyph\n")
        try await noProps.start()
        noProps.view.setSelectedRange(NSRange(location: 0, length: noProps.view.sourceUTF16Length))
        let noPropsPlain = try #require(noProps.view.selectionPlainText())
        #expect(noPropsPlain.hasPrefix("\u{e000} leading glyph"))
        await noProps.close()
    }

    @Test func localImageCacheResolvesMixedMultiLevelNfcNfdAndRejectsOutsideVault() async throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("hortus-nfc-nfd-\(UUID().uuidString)")
        let vault = dir.appendingPathComponent("vault")
        let outside = dir.appendingPathComponent("outside")
        let nestedDir = vault
            .appendingPathComponent("cafe\u{0301}", isDirectory: true)
            .appendingPathComponent("re\u{0301}sume\u{0301}", isDirectory: true)
        try FileManager.default.createDirectory(at: nestedDir, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: outside, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let imageURL = nestedDir.appendingPathComponent("na\u{00EF}ve.png")
        try MediaTests.writeImage(imageURL, width: 40, height: 20)
        let outsideImg = outside.appendingPathComponent("secret.png")
        try MediaTests.writeImage(outsideImg, width: 24, height: 24)
        let escapeLink = vault.appendingPathComponent("escape.png")
        try FileManager.default.createSymbolicLink(atPath: escapeLink.path, withDestinationPath: outsideImg.path)

        let cache = LocalImageCache()
        let mixedQuery = vault
            .appendingPathComponent("caf\u{00E9}", isDirectory: true)
            .appendingPathComponent("r\u{00E9}sum\u{00E9}", isDirectory: true)
            .appendingPathComponent("nai\u{0308}ve.png").path
        let decoded = await cache.decode(mixedQuery, vault: vault.path)
        #expect(decoded != nil)
        #expect(decoded?.width == 40)
        #expect(decoded?.height == 20)

        // 库外符号链接逃逸必须拒绝。
        #expect(await cache.decode(escapeLink.path, vault: vault.path) == nil)
        #expect(await cache.decode(outsideImg.path, vault: vault.path) == nil)
    }
}
