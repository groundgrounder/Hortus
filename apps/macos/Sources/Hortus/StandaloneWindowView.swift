import AppKit
import HortusCore
import SwiftUI

/// 轻量单文件窗口与大纲尺寸常量。
enum StandaloneToolbarLayout {
    nonisolated static let minimumWindowWidth: CGFloat = 620
    nonisolated static let minimumWindowHeight: CGFloat = 440
    nonisolated static let defaultWindowWidth: CGFloat = 920
    nonisolated static let defaultWindowHeight: CGFloat = 760
    nonisolated static let minOutlineWidth: CGFloat = 180
    nonisolated static let maxOutlineWidth: CGFloat = 380
}

@MainActor
struct StandaloneEditorPane: View {
    @Bindable var controller: StandaloneDocumentController

    var body: some View {
        let document = controller.document
        let path = controller.displayPath
        let imageRoot = controller.parentDir
        let hasNotice = document.issue != .none || document.readOnlyReason != nil
        VStack(spacing: 0) {
            if hasNotice {
                DocumentNotice(
                    document: document,
                    closeLabel: L10n.string("Close Window"),
                    onCloseMissing: { controller.requestClose() }
                )
            }
            ZStack {
                if EditorSurfacePolicy.usesRenderedReadingView(
                    isReading: document.reading,
                    fileKind: document.fileKind,
                    sourceMode: document.sourceMode
                ) {
                    ReadingText(
                        document: document,
                        path: path,
                        vault: imageRoot,
                        fontSize: controller.fontSize,
                        service: controller.diagrams,
                        core: nil,
                        openSource: { start, length in
                            controller.switchToEditing(anchor: start, selectionLength: length)
                        },
                        openSourceEntry: { start, length, viewportOffset, entryTarget in
                            controller.switchToEditing(
                                anchor: start,
                                selectionLength: length,
                                viewportOffset: viewportOffset,
                                entryTarget: entryTarget
                            )
                        },
                        remember: { _, _ in },
                        onFocus: { controller.enterFocus(block: $0) },
                        refreshToken: controller.diagramRefreshToken,
                        knowledgeHandle: nil,
                        knowledgeVersion: 0,
                        openLink: { target, heading in
                            controller.openWikiLink(target: target, heading: heading)
                        },
                        openResolvedLink: { _, _ in },
                        openSourceLink: { rawLink in
                            controller.openSourceLink(rawLink)
                        },
                        showTag: { _ in },
                        bodyFont: controller.bodyFont,
                        codeFont: controller.codeFont
                    )
                    .ignoresSafeArea(edges: hasNotice ? [] : .top)
                } else {
                    NoteText(
                        text: document.text,
                        path: path,
                        vault: imageRoot,
                        fontSize: controller.fontSize,
                        service: controller.diagrams,
                        core: nil,
                        document: document,
                        sourceMode: document.sourceMode,
                        readOnlySource: EditorSurfacePolicy.usesReadOnlySource(
                            isReading: document.reading,
                            fileKind: document.fileKind,
                            sourceMode: document.sourceMode
                        ),
                        remember: { _, _ in },
                        onFocus: { controller.enterFocus(block: $0) },
                        refreshToken: controller.diagramRefreshToken,
                        knowledgeHandle: nil,
                        knowledgeVersion: 0,
                        knowledgeLocked: controller.preparingClose || controller.closing,
                        openLink: { target, heading in
                            controller.openWikiLink(target: target, heading: heading)
                        },
                        openResolvedLink: { _, _ in },
                        openSourceLink: { rawLink in
                            controller.openSourceLink(rawLink)
                        },
                        openSourceEntry: { start, length, viewportOffset, entryTarget in
                            controller.switchToEditing(
                                anchor: start,
                                selectionLength: length,
                                viewportOffset: viewportOffset,
                                entryTarget: entryTarget
                            )
                        },
                        showTag: { _ in },
                        bodyFont: controller.bodyFont,
                        codeFont: controller.codeFont
                    )
                    .ignoresSafeArea(edges: hasNotice ? [] : .top)
                }
                if let session = controller.focusSession {
                    FocusOverlay(
                        session: session,
                        core: nil,
                        service: controller.diagrams,
                        fontSize: controller.fontSize,
                        revision: document.revision,
                        refreshToken: controller.diagramRefreshToken,
                        onExit: { controller.exitFocus() },
                        onJump: { controller.jumpFromFocus(range: $0) },
                        onCollapse: { _ in controller.refreshDiagramBodies() },
                        onPersist: { _, _, _ in },
                        onOpenLink: { target, heading in
                            controller.exitFocus(restore: false)
                            controller.openWikiLink(target: target, heading: heading)
                        }
                    )
                    .id(session.id)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .background(Color(nsColor: .textBackgroundColor).ignoresSafeArea(edges: .top))
                }
            }
            if FormatToolbarPolicy.isVisible(
                hasDocument: true,
                isReading: document.reading,
                isMarkdown: document.isMarkdown,
                inFocusMode: controller.focusSession != nil,
                isUserEnabled: controller.application?.showFormatToolbar ?? true
            ) {
                FormatToolbarView(
                    state: document.formatToolbarState,
                    isExternalLocked: controller.preparingClose || controller.closing
                ) { action in
                    _ = document.mountedTextView?.applyFormatAction(action)
                }
            }
            if let message = controller.noticeMessage {
                Text(message)
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .padding(.horizontal, 12)
                    .padding(.vertical, 6)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(.bar)
                    .accessibilityIdentifier("standalone-notice")
            }
        }
        .background(Color(nsColor: .textBackgroundColor))
    }
}

@MainActor
struct StandaloneOutlinePane: View {
    @Bindable var controller: StandaloneDocumentController

    var body: some View {
        OutlineHeadingList(document: controller.document) { heading in
            controller.revealHeading(heading)
        }
        .safeAreaInset(edge: .top, spacing: 0) {
            HStack {
                Text(L10n.string("Outline"))
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(.secondary)
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 14)
            .padding(.top, 4)
            .padding(.bottom, 4)
        }
        .accessibilityIdentifier("standalone-outline-drawer")
    }
}
