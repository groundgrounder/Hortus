import AppKit
import CoreText
import HortusCore
import Testing
@testable import Hortus

@Suite @MainActor
struct DiagramTests {
    private var root: URL {
        URL(fileURLWithPath: #filePath).deletingLastPathComponent().appendingPathComponent("../../../..").standardizedFileURL
    }

    @Test func coreTextWidthsMatchEveryPublicAndAvailablePrivateSpan() async throws {
        let root = root
        let result = try await Task.detached {
            let engine = try DiagramEngine()
            let manager = FileManager.default
            var files = try manager.contentsOfDirectory(at: root.appendingPathComponent("fixtures/mermaid/mindmap"), includingPropertiesForKeys: nil)
            files += try manager.contentsOfDirectory(at: root.appendingPathComponent("fixtures/mermaid/flowchart"), includingPropertiesForKeys: nil)
                .filter { !["unsupported.mmd", "class-styles.mmd"].contains($0.lastPathComponent) }
            let vault = root.appendingPathComponent("fixtures/vault-sample")
            let enumerator = manager.enumerator(at: vault, includingPropertiesForKeys: nil)!
            while let file = enumerator.nextObject() as? URL { if ["md", "markdown", "mkd", "mdown", "mkdn", "mmd"].contains(file.pathExtension) { files.append(file) } }
            let privateURL = root.appendingPathComponent("fixtures/mermaid/tree")
            if manager.fileExists(atPath: privateURL.path) {
                files += try manager.contentsOfDirectory(at: privateURL, includingPropertiesForKeys: nil).filter { $0.pathExtension == "md" }
            } else { print("私人样本缺失：跳过私人字宽检查") }
            var errors: [Double] = []
            for file in files {
                let source = try String(contentsOf: file, encoding: .utf8)
                let mmd = file.pathExtension == "mmd"
                for width in (file.path.contains("/flowchart/") ? [700.0, 1100] : [380.0, 700, 1100]) {
                    for dark in [false, true] {
                        let count = mmd ? 1 : diagramBlocks(note: source).count
                        for block in 0..<count {
                            let scene = try engine.render(source: source, mmd: mmd, block: UInt32(block + 1), width: width, dark: dark, collapsed: [])
                            let prepared = PreparedScene(scene: try DiagramScene(scene))
                            errors += prepared.lines.map { abs(CTLineGetTypographicBounds($0.1, nil, nil, nil) - $0.0.width) }
                        }
                    }
                }
            }
            errors.sort()
            return (errors.count, errors.last ?? 0, errors.isEmpty ? 0 : errors[Int(Double(errors.count - 1) * 0.95)])
        }.value
        print("字宽：spans=\(result.0) max=\(result.1) p95=\(result.2)")
        #expect(result.0 > 100)
        #expect(result.1 <= 0.5)
    }

    @Test func sourcePreservingTextKitAndAccessibility() async throws {
        let source = "开头😀\n\n```mermaid\nflowchart TB\nR[Root] --> A[Branch]\nA --> B[Leaf]\n```\n\n结尾\n"
        let service = DiagramService()
        let scroll = NSScrollView(frame: NSRect(x: 0, y: 0, width: 700, height: 500))
        let view = DiagramTextView(diagramLayout: true)
        view.frame = scroll.bounds
        view.textContainerInset = NSSize(width: 30, height: 24)
        view.textContainer?.lineFragmentPadding = 0
        view.textContainer?.widthTracksTextView = true
        view.isEditable = false
        view.isSelectable = true
        scroll.documentView = view
        let window = NSWindow(contentRect: scroll.frame, styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = scroll
        TestWindowSupport.present(window)
        defer { window.close() }
        let coordinator = NoteText.EditorCoordinator()
        coordinator.view = view
        view.textLayoutManager?.delegate = coordinator
        var toggled = false
        let input = NoteText(text: source, path: "note.md", vault: "test", fontSize: 15,
                                 service: service, core: nil) { _, nodes in toggled = !nodes.isEmpty }
        coordinator.update(input)
        try await wait(view)
        #expect(view.string == source)
        let pasteboard = NSPasteboard.withUniqueName()
        window.makeFirstResponder(view)
        pasteboard.declareTypes(view.writablePasteboardTypes, owner: nil)
        view.setSelectedRange(NSRange(location: 0, length: (source as NSString).length))
        #expect(view.writeSelection(to: pasteboard, types: view.writablePasteboardTypes))
        #expect(pasteboard.string(forType: .string) == source)
        pasteboard.releaseGlobally()
        #expect(view.textLayoutManager != nil)
        #expect(view.diagramViews.count == 1)
        let diagram = try #require(view.diagramViews[1])
        #expect(abs(diagram.frame.width - 640) < 0.1)
        #expect(diagram.frame.minY > 24)
        let nodes = try #require(diagram.accessibilityChildren() as? [NSAccessibilityElement])
        #expect(nodes.count == diagram.prepared.scene.hitRegions.count)
        #expect(nodes.map { $0.accessibilityLabel() } == diagram.prepared.scene.hitRegions.map(\.accessibilityLabel))
        #expect(nodes[0].isAccessibilityExpanded())
        #expect(nodes[0].accessibilityRole() == .disclosureTriangle)
        #expect(nodes[0].accessibilityPerformPress())
        try await wait(view)
        #expect(toggled)
        let folded = try #require(view.diagramViews[1])
        #expect(folded.prepared.scene.hitRegions.count == 1)
        #expect(folded.prepared.lines.map { $0.0.text }.joined().contains("+1"))
        #expect((folded.accessibilityChildren()?.first as? NSAccessibilityElement)?.isAccessibilityExpanded() == false)
        #expect((folded.accessibilityChildren()?.first as? NSAccessibilityElement) === nodes[0])
        #expect(view.string == source)
        view.layoutSubtreeIfNeeded()
        var followingY = 0.0
        let manager = try #require(view.textLayoutManager)
        let content = try #require(manager.textContentManager)
        manager.enumerateTextLayoutFragments(from: content.documentRange.location, options: []) { fragment in
            if content.offset(from: content.documentRange.location, to: fragment.rangeInElement.location) >= NSMaxRange(view.blocks[0].range) {
                followingY = max(followingY, fragment.layoutFragmentFrame.minY)
            }
            return true
        }
        #expect(followingY >= folded.frame.maxY - view.textContainerInset.height)
    }

    @Test func offscreenDiagramAppearsAfterNativeScrollAndSourceCanBeCleared() async throws {
        let source = "```mermaid\nmindmap\n  Root\n    First\n```\n" + String(repeating: "普通段落测试\n", count: 120)
            + "```mermaid\nflowchart TB\nA --> B\n```\n结尾\n"
        let scroll = NSScrollView(frame: NSRect(x: 0, y: 0, width: 700, height: 400))
        let view = DiagramTextView(diagramLayout: true)
        view.frame = scroll.bounds
        view.textContainer?.widthTracksTextView = true
        view.isVerticallyResizable = true
        scroll.documentView = view
        let window = NSWindow(contentRect: scroll.frame, styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = scroll
        TestWindowSupport.present(window)
        defer { window.close() }
        let coordinator = NoteText.EditorCoordinator()
        coordinator.view = view
        view.textLayoutManager?.delegate = coordinator
        let service = DiagramService()
        func input(_ source: String) -> NoteText {
            NoteText(text: source, path: "scroll.md", vault: "test", fontSize: 15, service: service, core: nil) { _, _ in }
        }
        coordinator.update(input(source))
        try await wait(view)
        let second = try #require(view.diagramViews[2])
        #expect(second.isHidden || second.frame.minY > 400)
        view.scrollRangeToVisible(NSRange(location: view.blocks[1].range.location, length: 1))
        try await Task.sleep(for: .milliseconds(40))
        view.layoutSubtreeIfNeeded()
        #expect(!second.isHidden)
        #expect(second.frame.minY > 400)
        #expect(second.frame.intersects(view.visibleRect))
        #expect(view.string == source)
        // 图尺寸改变只失效后文；结果仍须与强制整篇重排相同。
        for width in [420.0, 800.0] {
            scroll.setFrameSize(NSSize(width: width, height: 400))
            view.setFrameSize(NSSize(width: width, height: view.frame.height))
            try await wait(view)
            let manager = try #require(view.textLayoutManager)
            let content = try #require(manager.textContentManager)
            manager.ensureLayout(for: content.documentRange)
            view.needsLayout = true; view.layoutSubtreeIfNeeded()
            let projected = second.frame
            manager.invalidateLayout(for: content.documentRange)
            manager.ensureLayout(for: content.documentRange)
            view.needsLayout = true; view.layoutSubtreeIfNeeded()
            #expect(abs(projected.minY - second.frame.minY) <= 0.5)
            #expect(abs(projected.height - second.frame.height) <= 0.5)
        }
        coordinator.update(input(""))
        try await wait(view)
        #expect(view.string.isEmpty)
        #expect(view.diagramViews.isEmpty)
    }

    @Test func projectedElementsPreserveTheEnumerationEdgesInBothDirections() throws {
        let view = DiagramTextView(diagramLayout: true)
        view.string = "flowchart TB\nA --> B\nB --> C\n"
        let storage = try #require(view.diagramStorage)
        storage.diagrams = [NSRange(location: 0, length: (view.string as NSString).length)]
        var forward = 0
        let end = storage.enumerateTextElements(from: nil, options: []) { _ in forward += 1; return true }
        #expect(forward == 1)
        #expect(end?.compare(storage.documentRange.endLocation) == .orderedSame)
        var backward = 0
        let start = storage.enumerateTextElements(from: nil, options: [.reverse]) { _ in backward += 1; return true }
        #expect(backward == 1)
        #expect(start?.compare(storage.documentRange.location) == .orderedSame)
    }

    @Test func unsupportedAndMalformedDiagramsKeepSource() async throws {
        let service = DiagramService()
        for (source, reason) in [("zenuml\n  A->B: hi", L10n.string("Unsupported %@ diagram; showing source", "zenuml")),
                                 ("flowchart TB\nA --> B\nB ??? C", L10n.string("Syntax error on line %d; showing source", 3))] {
            let blocks = try await service.blocks(source: source, mmd: true, vault: "test", note: "x.mmd", core: nil)
            let result = await service.render(source: source, mmd: true, blocks: blocks, width: 700, dark: false)
            #expect(result[0].prepared == nil)
            #expect(result[0].reason == reason)
        }
    }

    @Test func tierOneNewDiagramsRenderNatively() async throws {
        let service = DiagramService()
        let cases: [(String, String, Int)] = [
            ("pie.mmd", "pie showData\n  title 占比\n  \"研发\" : 45\n  \"设计\" : 35\n  \"运营\" : 20\n", 3),
            ("timeline.mmd", "timeline\n  title 演进\n  2025 : 启动 : 原型\n  2026 : 发布\n", 5),
            ("quadrant.mmd", "quadrantChart\n  title 矩阵\n  x-axis 低 --> 高\n  y-axis 慢 --> 快\n  A: [0.7, 0.8]\n  B: [0.3, 0.4]\n", 2),
            ("gantt.mmd", "gantt\n  title 排期\n  dateFormat YYYY-MM-DD\n  设计 : done, d1, 2026-03-01, 3d\n  实现 : active, after d1, 5d\n", 2),
        ]
        for (name, source, expectedHits) in cases {
            let blocks = try await service.blocks(source: source, mmd: true, vault: "test", note: name, core: nil)
            let result = await service.render(source: source, mmd: true, blocks: blocks, width: 700, dark: false)
            let prepared = try #require(result[0].prepared, "\(name): \(result[0].reason ?? "No diagnostic")")
            #expect(result[0].sceneVersion == 2)
            #expect(result[0].reason == nil)
            #expect(prepared.scene.hitRegions.count == expectedHits)
        }
    }

    @Test func tierTwoNewDiagramsRenderNatively() async throws {
        let service = DiagramService()
        let cases: [(String, String, Int)] = [
            ("gitgraph.mmd", "gitGraph\n  title 分支演进\n  commit id: \"init\"\n  branch develop\n  commit id: \"feat\" type: HIGHLIGHT\n  checkout main\n  merge develop tag: \"v1.0\"\n", 5),
            ("xychart.mmd", "xychart-beta\n  title \"月度趋势\"\n  x-axis [一月, 二月, 三月, 四月]\n  y-axis \"指标\" 0 --> 100\n  bar \"实际\" [35, 62, 78, 94]\n  line \"目标\" [40, 55, 72, 88]\n", 8),
            ("journey.mmd", "journey\n  title 上手旅程\n  section 发现\n    打开应用: 5: 读者\n    浏览笔记: 4: 读者, 引擎\n  section 协作\n    审阅改动: 3: 读者, Agent\n", 3),
        ]
        for (name, source, expectedHits) in cases {
            let blocks = try await service.blocks(source: source, mmd: true, vault: "test", note: name, core: nil)
            let result = await service.render(source: source, mmd: true, blocks: blocks, width: 760, dark: false)
            let prepared = try #require(result[0].prepared, "\(name): \(result[0].reason ?? "No diagnostic")")
            #expect(result[0].sceneVersion == 2)
            #expect(result[0].reason == nil)
            #expect(prepared.scene.hitRegions.count == expectedHits)
        }
    }

    @Test func tierThreeNewDiagramsRenderNatively() async throws {
        let service = DiagramService()
        let cases: [(String, String, Int)] = [
            (
                "kanban.mmd",
                "kanban\n  title 迭代看板\n  todo[待办]\n    t1[解析器设计]@{ assigned: '林然', ticket: 'H-401', priority: 'High' }\n  doing[进行中]\n    t2[布局调优]@{ assigned: '陈序', ticket: 'H-402', priority: 'Normal' }\n  done[已完成]\n    t3[视觉核验]@{ priority: 'Low' }\n",
                6
            ),
            (
                "radar.mmd",
                "radar-beta\n  title 引擎能力对比\n  axis p[\"性能\"], a[\"美观\"], r[\"稳定\"], s[\"启动\"], m[\"内存\"]\n  curve c1[\"当前\"]{92, 88, 95, 90, 86}\n  curve c2[\"基线\"]{78, 72, 84, 80, 74}\n  min 0\n  max 100\n",
                7
            ),
            (
                "sankey.mmd",
                "sankey-beta\n  title 流量分配\n  \"搜索,直达\",落地页,60\n  推荐,落地页,40\n  落地页,转化,55\n  落地页,留存,45\n",
                5
            ),
            (
                "treemap.mmd",
                "treemap-beta\n  title 资源占比\n  \"内核\"\n    \"解析\": 25\n    \"布局\": 35\n  \"客户端\"\n    \"桌面\": 25\n    \"移动\": 15\n",
                6
            ),
        ]
        for (name, source, expectedHits) in cases {
            let blocks = try await service.blocks(source: source, mmd: true, vault: "test", note: name, core: nil)
            let result = await service.render(source: source, mmd: true, blocks: blocks, width: 760, dark: false)
            let prepared = try #require(result[0].prepared, "\(name): \(result[0].reason ?? "No diagnostic")")
            #expect(result[0].sceneVersion == 2)
            #expect(result[0].reason == nil)
            #expect(prepared.scene.hitRegions.count == expectedHits)
        }
    }

    @Test func tierFourNewDiagramsRenderNatively() async throws {
        let service = DiagramService()
        let cases: [(String, String, Int)] = [
            (
                "packet.mmd",
                "packet-beta\n  title TCP 报文头\n  0-15: \"源端口\"\n  16-31: \"目标端口\"\n  +32: \"序列号\"\n",
                3
            ),
            (
                "block.mmd",
                "block-beta\n  columns 3\n  a[\"客户端\"] b[\"网关\"] c[(\"主库\")]\n  a --> b\n  b -- \"读写\" --> c\n",
                3
            ),
            (
                "requirement.mmd",
                "requirementDiagram\n  requirement req_perf {\n    id: R-1\n    text: \"首屏 16ms 内响应\"\n    risk: High\n    verifymethod: Test\n  }\n  element render_core {\n    type: \"Core Engine\"\n    docref: \"docs/perf.md\"\n  }\n  render_core - satisfies -> req_perf\n",
                2
            ),
            (
                "architecture.mmd",
                "architecture-beta\n  group vpc(cloud)[生产集群]\n  service api(server)[网关服务] in vpc\n  service db(database)[关系库] in vpc\n  api:R --> L:db\n",
                3
            ),
            (
                "c4.mmd",
                "C4Container\n  title 笔记系统容器图\n  Person(u, \"作者\", \"日常写作与审阅\")\n  System_Boundary(sb, \"Hortus\") {\n    Container(app, \"桌面端\", \"Swift / GTK\", \"原生渲染\")\n    ContainerDb(store, \"库目录\", \"Markdown\", \"本地纯文本\")\n  }\n  Rel(u, app, \"使用\")\n  Rel(app, store, \"读写\", \"FS\")\n",
                4
            ),
        ]
        for (name, source, expectedHits) in cases {
            let blocks = try await service.blocks(source: source, mmd: true, vault: "test", note: name, core: nil)
            let result = await service.render(source: source, mmd: true, blocks: blocks, width: 760, dark: false)
            let prepared = try #require(result[0].prepared, "\(name): \(result[0].reason ?? "No diagnostic")")
            #expect(result[0].sceneVersion == 2)
            #expect(result[0].reason == nil)
            #expect(prepared.scene.hitRegions.count == expectedHits)
        }
    }

    @Test func sequenceDiagramsRenderNativelyWithSourceRanges() async throws {
        let source = "sequenceDiagram\nparticipant U as 你\nparticipant M as Hortus\nU->>M: 发送当前笔记\nM-->>U: 刷新阅读视图\nNote over U,M: 本地渲染\n"
        let service = DiagramService()
        let blocks = try await service.blocks(source: source, mmd: true, vault: "test", note: "seq.mmd", core: nil)
        let result = await service.render(source: source, mmd: true, blocks: blocks, width: 700, dark: false)
        let prepared = try #require(result[0].prepared, "\(result[0].reason ?? "No diagnostic")")
        #expect(result[0].sceneVersion == 2)
        #expect(result[0].reason == nil)
        #expect(prepared.scene.hitRegions.count == 5)
        #expect(prepared.scene.hitRegions.allSatisfy { !$0.canCollapse })
        let diagram = DiagramView(prepared: prepared)
        #expect(diagram.accessibilityNodeCount == 5)
        #expect(diagram.accessibilityEdgeCount == 4)
        let hit = try #require(prepared.scene.hitRegions.first(where: { $0.nodeId == "U" }))
        let range = try #require(diagram.sourceRange(at: CGPoint(x: hit.rect.cgRect.midX, y: hit.rect.cgRect.midY)))
        #expect((source as NSString).substring(with: range) == "participant U as 你")
        // 窄窗口与深色模式仍原生渲染，不回退源码。
        let dark = await service.render(source: source, mmd: true, blocks: result, width: 480, dark: true, requestGeneration: 2)
        #expect(dark[0].prepared != nil && dark[0].reason == nil)
    }

    @Test func mirroredParticipantDuplicateNodeIDsDoNotCrashUpdate() async throws {
        let messages = (0..<40).map { "U->>M: 第\($0)步" }.joined(separator: "\n")
        let source = "sequenceDiagram\nparticipant U as 你\nparticipant M as Hortus\n" + messages + "\n"
        let changed = source.replacingOccurrences(of: "participant M as Hortus", with: "participant M as 宿主")
        let firstService = DiagramService()
        let secondService = DiagramService()
        let firstBlocks = try await firstService.blocks(source: source, mmd: true, vault: "test",
                                                        note: "seq.mmd", core: nil)
        let firstResult = await firstService.render(source: source, mmd: true, blocks: firstBlocks,
                                                    width: 700, dark: false)
        let first = try #require(firstResult.first?.prepared)
        let ids = first.scene.hitRegions.map(\.nodeId)
        #expect(Set(ids).count == ids.count, "高时序图镜像胶囊应使用独立 nodeId")
        #expect(ids.contains("U#mirror") && ids.contains("M#mirror"), "高时序图应出现顶部/底部镜像胶囊")
        let secondBlocks = try await secondService.blocks(source: changed, mmd: true, vault: "test",
                                                          note: "seq.mmd", core: nil)
        let secondResult = await secondService.render(source: changed, mmd: true, blocks: secondBlocks,
                                                      width: 700, dark: false)
        let second = try #require(secondResult.first?.prepared)
        let view = DiagramView(prepared: first)
        view.update(second)
        #expect(view.accessibilityNodeCount == second.scene.hitRegions.count)
        #expect(Set(second.scene.hitRegions.map(\.nodeId)).count == second.scene.hitRegions.count)

        // 即使上游场景出现重复 nodeId，Swift 侧更新也必须去重而不触发运行时陷阱。
        func duplicateMirrorIDs(_ prepared: PreparedScene) throws -> PreparedScene {
            let hits = prepared.scene.hitRegions.map { hit in
                var copy = hit
                if copy.nodeId.hasSuffix("#mirror") {
                    copy.nodeId = String(copy.nodeId.dropLast("#mirror".count))
                }
                return copy
            }
            let data = SceneData(schemaVersion: 2, identity: prepared.scene.identity, previous: nil,
                                 graphMetrics: prepared.scene.graphMetrics, width: prepared.scene.width,
                                 height: prepared.scene.height, primitives: prepared.scene.primitives,
                                 hitRegions: hits, wireBytes: 0, layoutMs: 0, semanticJson: nil,
                                 diagramKind: prepared.scene.sceneData.diagramKind)
            return PreparedScene(scene: try DiagramScene(data), sourceRanges: prepared.sourceRanges,
                                 edgeRanges: prepared.edgeRanges, edgeLabels: prepared.edgeLabels)
        }
        let dupFirst = try duplicateMirrorIDs(first)
        let dupSecond = try duplicateMirrorIDs(second)
        #expect(Set(dupFirst.scene.hitRegions.map(\.nodeId)).count < dupFirst.scene.hitRegions.count)
        let dupView = DiagramView(prepared: dupFirst)
        dupView.update(dupSecond)
        #expect(dupView.accessibilityNodeCount == dupSecond.scene.hitRegions.count)
    }

    @Test func classAndErDiagramsRenderNativelyWithSourceRanges() async throws {
        let source = "序😀\r\n\r\n```mermaid\r\nclassDiagram\r\nclass Order {\r\n  +id: UUID\r\n}\r\nOrder \"1\" *-- \"1..*\" LineItem : contains\r\n```\r\n\r\n```mermaid\r\nerDiagram\r\nUSER ||--o{ ORDER : places\r\n```\r\n"
        let service = DiagramService()
        let blocks = try await service.blocks(source: source, mmd: false, vault: "test", note: "uml.md", core: nil)
        let result = await service.render(source: source, mmd: false, blocks: blocks, width: 700, dark: true)
        #expect(result.count == 2)
        for block in result {
            let prepared = try #require(block.prepared, "\(block.reason ?? "No diagnostic")")
            #expect(block.sceneVersion == 2)
            #expect(prepared.acceptsInteraction)
            #expect(prepared.scene.hitRegions.allSatisfy { !$0.canCollapse })
            let ids = prepared.scene.hitRegions.map(\.nodeId)
            #expect(Set(ids).count == ids.count, "UML 图全部命中区域必须使用唯一 nodeId")
            #expect(ids.contains { $0.hasPrefix("relation-") })
        }
        let classPrepared = try #require(result[0].prepared)
        let classView = DiagramView(prepared: classPrepared)
        let order = try #require(classPrepared.scene.hitRegions.first(where: { $0.nodeId == "class-Order" }))
        let orderRange = try #require(classView.sourceRange(at: CGPoint(x: order.rect.cgRect.midX, y: order.rect.cgRect.midY)))
        #expect((source as NSString).substring(with: orderRange) == "class Order {")
        let relation = try #require(classPrepared.scene.hitRegions.first(where: { $0.nodeId == "relation-0" }))
        let relationRange = try #require(classView.sourceRange(at: CGPoint(x: relation.rect.cgRect.midX, y: relation.rect.cgRect.midY)))
        #expect((source as NSString).substring(with: relationRange).contains("contains"))
        let erPrepared = try #require(result[1].prepared)
        let erView = DiagramView(prepared: erPrepared)
        let user = try #require(erPrepared.scene.hitRegions.first(where: { $0.nodeId == "entity-USER" }))
        let userRange = try #require(erView.sourceRange(at: CGPoint(x: user.rect.cgRect.midX, y: user.rect.cgRect.midY)))
        #expect((source as NSString).substring(with: userRange) == "USER")

        let editor = try EditingTests.Fixture(source)
        try await editor.ready()
        let live = try #require(editor.view.diagramViews.values.first { $0.prepared.sourceRanges["class-Order"] != nil })
        let classRange = try #require(live.prepared.sourceRanges["class-Order"])
        editor.view.applySourceHighlight(caret: classRange.location)
        #expect(live.highlightedNodeID == "class-Order")
        editor.view.applySourceHighlight(caret: (editor.view.string as NSString).range(of: "contains").location)
        #expect(live.highlightedNodeID == "relation-0")
        editor.view.applySourceHighlight(caret: 0)
        #expect(live.highlightedNodeID == nil)
        await editor.close()
    }

    @Test func stateDiagramsRenderNativelyWithSourceRanges() async throws {
        let source = "序😀\r\n\r\n> ~~~mermaid\r\n> stateDiagram-v2\r\n> state \"TCP 租借\" as Lease\r\n> [*] --> Lease\r\n> Lease --> [*] : FIN\r\n> ~~~\r\n"
        let service = DiagramService()
        let blocks = try await service.blocks(source: source, mmd: false, vault: "test", note: "state.md", core: nil)
        let result = await service.render(source: source, mmd: false, blocks: blocks, width: 700, dark: true)
        let block = try #require(result.first)
        let prepared = try #require(block.prepared, "\(block.reason ?? "No diagnostic")")
        #expect(block.sceneVersion == 2)
        #expect(prepared.acceptsInteraction)
        #expect(prepared.scene.hitRegions.count == 5)
        #expect(prepared.scene.hitRegions.allSatisfy { !$0.canCollapse })
        let diagram = DiagramView(prepared: prepared)
        #expect(diagram.accessibilityNodeCount == 5)
        #expect(diagram.accessibilityEdgeCount == 2)
        let hit = try #require(prepared.scene.hitRegions.first(where: { $0.nodeId == "state-Lease" }))
        let range = try #require(diagram.sourceRange(at: CGPoint(x: hit.rect.cgRect.midX, y: hit.rect.cgRect.midY)))
        #expect((source as NSString).substring(with: range) == "state \"TCP 租借\" as Lease")

        let editor = try EditingTests.Fixture(source)
        try await editor.ready()
        let live = try #require(editor.view.diagramViews[1])
        let editorRange = try #require(live.prepared.sourceRanges["state-Lease"])
        editor.view.applySourceHighlight(caret: editorRange.location)
        #expect(live.highlightedNodeID == "state-Lease")
        editor.view.applySourceHighlight(caret: (editor.view.string as NSString).range(of: "FIN").location)
        #expect(live.highlightedNodeID == "transition-1")
        editor.view.applySourceHighlight(caret: 0)
        #expect(live.highlightedNodeID == nil)
        await editor.close()
    }

    @Test func graphSourceRangesAccessibilityAndFailureRetention() async throws {
        let source = "前言😀\r\n\r\n```mermaid\r\nflowchart LR\r\nA[中文😀 é] -->|是| C{决定}\r\nB(备用) --> C\r\nC -.-> A\r\n```\r\n"
        let service = DiagramService()
        let blocks = try await service.blocks(source: source, mmd: false, vault: "test", note: "graph.md", core: nil)
        let result = await service.render(source: source, mmd: false, blocks: blocks, width: 700, dark: false, requestGeneration: 1)
        let prepared = try #require(result[0].prepared, "\(result[0].reason ?? "No diagnostic")")
        #expect(prepared.acceptsInteraction)
        #expect(result[0].sceneVersion == 2)
        #expect(prepared.edgeRanges.count == 3)
        let diagram = DiagramView(prepared: prepared)
        let children = try #require(diagram.accessibilityChildren() as? [NSAccessibilityElement])
        let hit = try #require(prepared.scene.hitRegions.first(where: { $0.nodeId == "A" }))
        let range = try #require(diagram.sourceRange(at: CGPoint(x: hit.rect.cgRect.midX, y: hit.rect.cgRect.midY)))
        #expect((source as NSString).substring(with: range) == "A[中文😀 é]")
        #expect(diagram.accessibilityNodeCount == 3)
        #expect(diagram.accessibilityEdgeCount == 3)
        let dark = await service.render(source: source, mmd: false, blocks: result, width: 900, dark: true, requestGeneration: 2)
        diagram.update(try #require(dark[0].prepared))
        let updated = try #require(diagram.accessibilityChildren() as? [NSAccessibilityElement])
        #expect(children.count == updated.count)
        #expect(zip(children, updated).allSatisfy { $0 === $1 })
        let brokenSource = source.replacingOccurrences(of: "C -.-> A", with: "C ??? A")
        let brokenBlocks = try await service.blocks(source: brokenSource, mmd: false, vault: "test", note: "graph.md", core: nil)
        let failed = await service.render(source: brokenSource, mmd: false, blocks: brokenBlocks, width: 900, dark: true, requestGeneration: 3)
        #expect(failed[0].prepared != nil)
        #expect(failed[0].prepared?.acceptsInteraction == false)
        #expect(failed[0].reason != nil)
        let otherBlocks = try await service.blocks(source: brokenSource, mmd: false, vault: "test", note: "other.md", core: nil)
        let other = await service.render(source: brokenSource, mmd: false, blocks: otherBlocks, width: 900, dark: true)
        #expect(other[0].prepared == nil)
    }

    @Test func insertingAndDeletingFailedBlockNeverBorrowsAnotherDiagram() async throws {
        let valid = "```mermaid\nflowchart LR\nA[Existing] --> C\nB --> C\n```\n"
        let bad = "```mermaid\nflowchart TB\nX ??? Y\n```\n"
        let service = DiagramService()
        func render(_ source: String) async throws -> [NoteDiagram] {
            let blocks = try await service.blocks(source: source, mmd: false, vault: "test", note: "insert.md", core: nil)
            return await service.render(source: source, mmd: false, blocks: blocks, width: 700, dark: false)
        }
        let first = try await render(valid)
        #expect(first[0].prepared != nil)
        let inserted = try await render(bad + valid)
        #expect(inserted.count == 2)
        #expect(inserted[0].prepared == nil)
        #expect(inserted[0].previous == nil)
        #expect(inserted[0].reason != nil)
        #expect(inserted[1].prepared?.scene.hitRegions.contains(where: { $0.label == "Existing" }) == true)
        #expect(inserted[0].sourceStart != inserted[1].sourceStart)
        let restored = try await render(valid)
        #expect(restored.count == 1)
        #expect(restored[0].reason == nil)
        #expect(restored[0].prepared?.scene.hitRegions.count == 3)
        var moved = restored[0]
        moved.sourceStart += 1
        moved.prepared = nil; moved.previous = nil
        moved.inherit(restored[0])
        #expect(moved.prepared == nil && moved.previous == nil)
    }

    @Test func graphWindowServicesAndRapidGenerationsStayIsolated() async throws {
        let source = "flowchart LR\nA[甲😀] --> C((汇合))\nB[乙] --> C\n"
        func surface(width: Double) -> (NSWindow, DiagramTextView, NoteText.EditorCoordinator) {
            let scroll = NSScrollView(frame: NSRect(x: 0, y: 0, width: width, height: 500))
            let view = DiagramTextView(diagramLayout: true)
            view.frame = scroll.bounds
            view.textContainer?.widthTracksTextView = true
            scroll.documentView = view
            let window = NSWindow(contentRect: scroll.frame, styleMask: [.borderless], backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            window.contentView = scroll
            TestWindowSupport.present(window)
            let coordinator = NoteText.EditorCoordinator()
            coordinator.view = view
            return (window, view, coordinator)
        }
        let (leftWindow, left, leftCoordinator) = surface(width: 700)
        let (rightWindow, right, rightCoordinator) = surface(width: 1100)
        let leftService = DiagramService(), rightService = DiagramService()
        defer {
            leftCoordinator.detach(); rightCoordinator.detach()
            leftWindow.close(); rightWindow.close()
        }
        func input(_ source: String, service: DiagramService) -> NoteText {
            NoteText(text: source, path: "same.mmd", vault: "test", fontSize: 15, service: service, core: nil) { _, _ in }
        }
        leftCoordinator.update(input(source, service: leftService))
        rightCoordinator.update(input(source, service: rightService))
        try await wait(left); try await wait(right)
        let rightScene = try #require(right.blocks.first?.prepared)
        for generation in 0..<10 {
            let changed = source.replacingOccurrences(of: "甲😀", with: "更新😀\(generation)")
            leftCoordinator.update(input(changed, service: leftService))
            leftCoordinator.schedule(force: true)
            await Task.yield()
        }
        try await wait(left)
        #expect(left.string.contains("更新😀9"))
        #expect(left.blocks.first?.prepared?.scene.hitRegions.contains(where: { $0.label == "更新😀9" }) == true)
        #expect(right.string == source)
        #expect(right.blocks.first?.prepared === rightScene)
        #expect(left.blocks.first?.prepared?.scene.width != rightScene.scene.width)
        leftCoordinator.schedule(force: true)
        leftCoordinator.detach()
        try await Task.sleep(for: .milliseconds(50))
        #expect(left.blocks.isEmpty)
        #expect(leftCoordinator.retainedBlockCount == 0)
        #expect(right.blocks.first?.prepared === rightScene)
    }

    @Test func editorScrollbarStylesKeepSceneWidthStable() async throws {
        let source = "```mermaid\nflowchart TB\nA --> B\nB --> C\n```\n"
            + String(repeating: "普通正文。\n\n", count: 100)
        let scroll = DiagramScrollView(frame: NSRect(x: 0, y: 0, width: 700, height: 400))
        scroll.hasVerticalScroller = true
        scroll.autohidesScrollers = true
        scroll.scrollerStyle = .legacy
        let view = DiagramTextView(diagramLayout: true)
        view.frame = NSRect(x: 0, y: 0, width: scroll.stableContentWidth,
                            height: scroll.contentView.bounds.height)
        view.isVerticallyResizable = true
        view.textContainerInset = NSSize(width: 30, height: 24)
        view.textContainer?.lineFragmentPadding = 0
        view.textContainer?.widthTracksTextView = true
        scroll.documentView = view
        let window = NSWindow(contentRect: scroll.frame, styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = scroll
        TestWindowSupport.present(window)
        let coordinator = NoteText.EditorCoordinator()
        defer {
            coordinator.detach()
            window.close()
        }
        coordinator.view = view
        view.textLayoutManager?.delegate = coordinator
        let service = DiagramService()
        coordinator.update(NoteText(text: source, path: "scroll.md", vault: "test", fontSize: 15,
                                    service: service, core: nil) { _, _ in })
        try await wait(view)
        let legacyWidth = view.layoutContentWidth
        #expect(abs(legacyWidth - (scroll.stableContentWidth - 60)) <= 0.5)
        #expect(view.blocks.compactMap { $0.prepared?.scene.width }
            .allSatisfy { abs($0 - legacyWidth) <= 0.5 })

        let legacyRenders = view.layoutRenderCount
        for height in [100.0, 5_000, 120, 8_000, 200] {
            view.setFrameSize(NSSize(width: view.frame.width, height: height))
            scroll.layoutSubtreeIfNeeded()
            try await Task.sleep(for: .milliseconds(20))
        }
        try await wait(view)
        #expect(view.layoutRenderCount == legacyRenders)

        scroll.scrollerStyle = .overlay
        NotificationCenter.default.post(name: NSScroller.preferredScrollerStyleDidChangeNotification, object: nil)
        try await wait(view)
        let overlayWidth = view.layoutContentWidth
        #expect(abs(overlayWidth - (scroll.stableContentWidth - 60)) <= 0.5)
        #expect(view.blocks.compactMap { $0.prepared?.scene.width }
            .allSatisfy { abs($0 - overlayWidth) <= 0.5 })
        let overlayRenders = view.layoutRenderCount
        for height in [100.0, 5_000, 120, 8_000, 200] {
            view.setFrameSize(NSSize(width: view.frame.width, height: height))
            scroll.layoutSubtreeIfNeeded()
            try await Task.sleep(for: .milliseconds(20))
        }
        try await wait(view)
        #expect(view.layoutRenderCount == overlayRenders)
    }

    @Test func utfRangesRejectTruncatedScalarsAndSurrogates() {
        let source = "甲😀\r\né乙"
        let bytes = source.utf8.count
        let full = DiagramService.sourceRange(start: 0, end: UInt64(bytes), in: source)
        #expect(full == NSRange(location: 0, length: (source as NSString).length))
        #expect(DiagramService.sourceRange(start: 1, end: 3, in: source) == nil)
        #expect(DiagramService.sourceRange(start: 3, end: 5, in: source) == nil)
        #expect(DiagramService.sourceRange(start: 7, end: UInt64(bytes + 1), in: source) == nil)
        #expect(DiagramService.byteRange(NSRange(location: 2, length: 1), in: source) == nil)
        #expect(DiagramService.byteRange(NSRange(location: 0, length: (source as NSString).length), in: source) == 0..<bytes)
    }

    @Test func cachedSourceOffsetsValidateEveryScalarBoundary() {
        let source = "甲😀\r\né乙"
        let offsets = DiagramSourceOffsets(source)
        var byte: UInt64 = 0, unit = 0
        for scalar in source.unicodeScalars {
            let bytes = UInt64(scalar.utf8.count), units = scalar.utf16.count
            #expect(offsets.range(start: byte, end: byte + bytes) == NSRange(location: unit, length: units))
            if bytes > 1 { #expect(offsets.range(start: byte + 1, end: byte + bytes) == nil) }
            byte += bytes; unit += units
        }
        #expect(offsets.range(start: 0, end: byte) == NSRange(location: 0, length: unit))
        #expect(offsets.range(start: byte, end: byte + 1) == nil)
        #expect(offsets.range(start: 2, end: 1) == nil)
        #expect(offsets.range(start: UInt64.max, end: UInt64.max) == nil)
    }

    @Test func nestedSubgraphsV11ShapesAndFrontmatterRenderNatively() async throws {
        let source = """
        ---
        title: 原生渲染综合验证
        config:
          theme: neutral
        ---
        flowchart LR
          subgraph input[输入阶段]
            direction TB
            A@{ shape: doc, label: "规范" } --> B@{ shape: cloud, label: "清洗" }
            subgraph validation[校验]
              V[/类型检查\\] --> W[\\数值检查/]
            end
            B --> V
          end
          subgraph output[输出阶段]
            C@{ shape: delay, label: "缓冲" } --> D@{ shape: notch-rect, label: "归档" }
          end
          input --> output
          B -.-> D
        """
        let engine = try DiagramEngine()
        for dark in [false, true] {
            let sceneData = try engine.render(source: source, mmd: true, block: 1, width: 760, dark: dark, collapsed: [])
            let diagramScene = try DiagramScene(sceneData)
            let prepared = PreparedScene(scene: diagramScene)
            #expect(prepared.scene.width == 760)
            #expect(prepared.scene.height > 100)
            #expect(prepared.lines.map(\.0.text).joined().contains("原生渲染综合验证"))
            // 校验内层容器命中优先于外层容器（零改动 SceneRenderer.topHit 契约）。
            let innerHit = try #require(prepared.scene.hitRegions.first { $0.nodeId == "validation" })
            let outerHit = try #require(prepared.scene.hitRegions.first { $0.nodeId == "input" })
            #expect(outerHit.rect.cgRect.contains(innerHit.rect.cgRect))
            let probe = CGPoint(x: innerHit.rect.x + 8, y: innerHit.rect.y + 8)
            #expect(prepared.topHit(at: probe)?.nodeId == "validation")
            // 校验 screen-consistent scene_svg 导出逐字节一致。
            let exported = try sceneSvg(scene: sceneData)
            let direct = try engine.renderSvg(source: source, mmd: true, block: 1, width: 760, dark: dark, collapsed: [])
            #expect(exported == direct)
        }
    }

    private func wait(_ view: DiagramTextView) async throws {
        for _ in 0..<250 {
            if !view.diagramPending { view.layoutSubtreeIfNeeded(); return }
            try await Task.sleep(for: .milliseconds(20))
        }
        Issue.record("图排版超时")
    }
}
