import AppKit

/// 统一的单轴锁定嵌套滚动容器：供宽表格/宽公式（横向）及失败回退源码框（竖向）共用，
/// 避免两套手势状态机漂移；整场触控板接触与惯性保持成对相位送达，孤立外层惯性一律透传 `.outer`。
@MainActor
class AxisLockedScrollView: NSScrollView {
    enum LockAxis {
        case horizontal
        case vertical
    }

    private enum GestureRoute {
        case undecided
        case outer
        case inner
    }

    /// 触控板起手微量偏移阈值：吸收首帧 1–2 pt 的斜向抖动，避免把垂直起手误锁为横向滚动。
    private static let axisLockThreshold: CGFloat = 2.0
    /// 接触结束到惯性开始、以及相邻惯性帧之间的连续时间窗（秒）。
    private static let momentumContinuityWindow: TimeInterval = 0.25

    let lockAxis: LockAxis

    private var activeGesture: GestureRoute?
    private var lastTouchRoute: GestureRoute?
    private var lastTouchEndedTimestamp: TimeInterval?
    private var activeMomentum: GestureRoute?
    private var lastMomentumTimestamp: TimeInterval?
    private var pendingEvents: [NSEvent] = []
    private var pendingAbsPrimary: CGFloat = 0
    private var pendingAbsCross: CGFloat = 0
    private var pendingSignedPrimary: CGFloat = 0

    init(axis: LockAxis, frame frameRect: NSRect = .zero) {
        self.lockAxis = axis
        super.init(frame: frameRect)
        configureScrollBehavior()
    }

    required init?(coder: NSCoder) {
        self.lockAxis = .horizontal
        super.init(coder: coder)
        configureScrollBehavior()
    }

    private func configureScrollBehavior() {
        switch lockAxis {
        case .horizontal:
            hasVerticalScroller = false
            verticalScrollElasticity = .none
        case .vertical:
            hasHorizontalScroller = false
            horizontalScrollElasticity = .none
        }
    }

    private var canScrollAlongAxis: Bool {
        guard let documentBounds = documentView?.bounds else { return false }
        switch lockAxis {
        case .horizontal:
            return documentBounds.width > contentView.bounds.width + 0.5
        case .vertical:
            return documentBounds.height > contentView.bounds.height + 0.5
        }
    }

    private func isAtAxisEdge(for signedDelta: CGFloat) -> Bool {
        guard let documentBounds = documentView?.bounds else { return true }
        switch lockAxis {
        case .horizontal:
            let maxX = max(0, documentBounds.width - contentView.bounds.width)
            let originX = contentView.bounds.origin.x
            let atLeadingEdge = originX <= 0.5 && signedDelta > 0
            let atTrailingEdge = originX >= maxX - 0.5 && signedDelta < 0
            return atLeadingEdge || atTrailingEdge
        case .vertical:
            let maxY = max(0, documentBounds.height - contentView.bounds.height)
            let originY = contentView.bounds.origin.y
            let atTopEdge = originY <= 0.5 && signedDelta > 0
            let atBottomEdge = originY >= maxY - 0.5 && signedDelta < 0
            return atTopEdge || atBottomEdge
        }
    }

    private func isWithinWindow(_ previous: TimeInterval?, now: TimeInterval) -> Bool {
        guard let previous else { return false }
        let dt = now - previous
        return dt >= 0 && dt <= Self.momentumContinuityWindow
    }

    private func validLastTouchRoute(at timestamp: TimeInterval) -> GestureRoute? {
        guard let route = lastTouchRoute, isWithinWindow(lastTouchEndedTimestamp, now: timestamp) else {
            return nil
        }
        return route
    }

    private func validActiveMomentum(at timestamp: TimeInterval) -> GestureRoute? {
        guard let route = activeMomentum, isWithinWindow(lastMomentumTimestamp, now: timestamp) else {
            return nil
        }
        return route
    }

    private func clearPending() {
        pendingEvents.removeAll(keepingCapacity: true)
        pendingAbsPrimary = 0
        pendingAbsCross = 0
        pendingSignedPrimary = 0
    }

    private func resetAllGestureState() {
        activeGesture = nil
        lastTouchRoute = nil
        lastTouchEndedTimestamp = nil
        activeMomentum = nil
        lastMomentumTimestamp = nil
        clearPending()
    }

    private func dispatch(_ event: NSEvent, to route: GestureRoute) {
        switch route {
        case .outer, .undecided:
            nextResponder?.scrollWheel(with: event)
        case .inner:
            super.scrollWheel(with: event)
        }
    }

    private func extractDeltas(from event: NSEvent, phase: NSEvent.Phase, momentum: NSEvent.Phase) -> (signedPrimary: CGFloat, absPrimary: CGFloat, absCross: CGFloat) {
        let rawDx = event.scrollingDeltaX
        let rawDy = event.scrollingDeltaY
        switch lockAxis {
        case .horizontal:
            let isShiftMouseWheelHorizontal = phase.isEmpty && momentum.isEmpty
                && !event.hasPreciseScrollingDeltas
                && event.modifierFlags.contains(.shift)
                && rawDx == 0 && rawDy != 0
            let signedX = isShiftMouseWheelHorizontal ? rawDy : rawDx
            return (signedX, abs(signedX), isShiftMouseWheelHorizontal ? 0 : abs(rawDy))
        case .vertical:
            return (rawDy, abs(rawDy), abs(rawDx))
        }
    }

    private func decideRoute(absPrimary: CGFloat, absCross: CGFloat, signedPrimary: CGFloat, terminal: Bool) -> GestureRoute? {
        guard absPrimary > 0 || absCross > 0 else {
            return terminal ? .outer : nil
        }
        if !terminal && max(absPrimary, absCross) < Self.axisLockThreshold {
            return nil
        }
        if absCross >= absPrimary {
            return .outer
        }
        switch lockAxis {
        case .horizontal:
            if absCross > 0 && isAtAxisEdge(for: signedPrimary) {
                return .outer
            }
            return .inner
        case .vertical:
            return isAtAxisEdge(for: signedPrimary) ? .outer : .inner
        }
    }

    private func flushUndecidedToOuter(including event: NSEvent? = nil) {
        let buffered = pendingEvents
        clearPending()
        for bufferedEvent in buffered {
            nextResponder?.scrollWheel(with: bufferedEvent)
        }
        if let event {
            nextResponder?.scrollWheel(with: event)
        }
    }

    private func resolveUndecidedIfReady(terminal: Bool, timestamp: TimeInterval) {
        guard let route = decideRoute(
            absPrimary: pendingAbsPrimary,
            absCross: pendingAbsCross,
            signedPrimary: pendingSignedPrimary,
            terminal: terminal
        ) else {
            if terminal {
                clearPending()
                activeGesture = nil
                lastTouchRoute = nil
                lastTouchEndedTimestamp = nil
            }
            return
        }
        let buffered = pendingEvents
        clearPending()
        activeGesture = terminal ? nil : route
        lastTouchRoute = route
        lastTouchEndedTimestamp = terminal ? timestamp : nil
        for bufferedEvent in buffered {
            dispatch(bufferedEvent, to: route)
        }
    }

    override func scrollWheel(with event: NSEvent) {
        let phase = event.phase
        let momentum = event.momentumPhase

        if !canScrollAlongAxis {
            // 若当前已锁定 `.inner` 接触或惯性手势，即使滚动能力中途翻转为 false，
            // 仍须继续向 super 交付直至收到 `.ended`/`.cancelled`，确保相位完整配对。
            if !phase.isEmpty, activeGesture == .inner {
                if phase.contains(.ended) || phase.contains(.cancelled) {
                    activeGesture = nil
                    if phase.contains(.cancelled) {
                        lastTouchRoute = nil
                        lastTouchEndedTimestamp = nil
                    } else {
                        lastTouchRoute = .inner
                        lastTouchEndedTimestamp = event.timestamp
                    }
                }
                super.scrollWheel(with: event)
                return
            }
            if !momentum.isEmpty {
                if validActiveMomentum(at: event.timestamp) == .inner {
                    if momentum.contains(.ended) || momentum.contains(.cancelled) {
                        activeMomentum = nil
                        lastMomentumTimestamp = nil
                        lastTouchRoute = nil
                        lastTouchEndedTimestamp = nil
                    } else {
                        lastMomentumTimestamp = event.timestamp
                    }
                    super.scrollWheel(with: event)
                    return
                }
                if momentum.contains(.began), validLastTouchRoute(at: event.timestamp) == .inner {
                    lastTouchRoute = nil
                    lastTouchEndedTimestamp = nil
                    activeMomentum = .inner
                    lastMomentumTimestamp = event.timestamp
                    super.scrollWheel(with: event)
                    return
                }
            }
            if activeGesture == .undecided && !pendingEvents.isEmpty {
                flushUndecidedToOuter(including: event)
                resetAllGestureState()
                return
            }
            resetAllGestureState()
            nextResponder?.scrollWheel(with: event)
            return
        }

        let (signedPrimary, absPrimary, absCross) = extractDeltas(from: event, phase: phase, momentum: momentum)

        // 传统鼠标滚轮或无相位离散事件：按当帧方向与边界即时分流。
        if phase.isEmpty && momentum.isEmpty {
            resetAllGestureState()
            let forwardOuter: Bool
            switch lockAxis {
            case .horizontal:
                forwardOuter = (absPrimary == 0 && absCross == 0)
                    || (absCross > 0 && absCross >= absPrimary)
                    || (absCross > 0 && isAtAxisEdge(for: signedPrimary))
            case .vertical:
                forwardOuter = absPrimary == 0 || isAtAxisEdge(for: signedPrimary)
            }
            dispatch(event, to: forwardOuter ? .outer : .inner)
            return
        }

        // 触控板/精密设备的接触阶段：整场手势保持同一接收者，确保相位成对送达。
        if !phase.isEmpty {
            if phase.contains(.mayBegin) {
                resetAllGestureState()
                activeGesture = .undecided
                pendingEvents.append(event)
                return
            }
            if phase.contains(.began) {
                if activeGesture != .undecided {
                    resetAllGestureState()
                    activeGesture = .undecided
                }
                pendingEvents.append(event)
                pendingAbsPrimary += absPrimary
                pendingAbsCross += absCross
                pendingSignedPrimary += signedPrimary
                let isCombinedTerminal = phase.contains(.ended) || phase.contains(.cancelled)
                if phase.contains(.cancelled) {
                    flushUndecidedToOuter()
                    resetAllGestureState()
                } else {
                    resolveUndecidedIfReady(terminal: isCombinedTerminal, timestamp: event.timestamp)
                }
                return
            }
            if phase.contains(.ended) || phase.contains(.cancelled) {
                let isCancelled = phase.contains(.cancelled)
                switch activeGesture {
                case .undecided:
                    if isCancelled {
                        flushUndecidedToOuter(including: event)
                        resetAllGestureState()
                    } else {
                        pendingEvents.append(event)
                        pendingAbsPrimary += absPrimary
                        pendingAbsCross += absCross
                        pendingSignedPrimary += signedPrimary
                        resolveUndecidedIfReady(terminal: true, timestamp: event.timestamp)
                    }
                case .outer:
                    activeGesture = nil
                    if isCancelled {
                        lastTouchRoute = nil
                        lastTouchEndedTimestamp = nil
                    } else {
                        lastTouchRoute = .outer
                        lastTouchEndedTimestamp = event.timestamp
                    }
                    nextResponder?.scrollWheel(with: event)
                case .inner:
                    activeGesture = nil
                    if isCancelled {
                        lastTouchRoute = nil
                        lastTouchEndedTimestamp = nil
                    } else {
                        lastTouchRoute = .inner
                        lastTouchEndedTimestamp = event.timestamp
                    }
                    super.scrollWheel(with: event)
                case nil:
                    if isCancelled {
                        let fallback = validLastTouchRoute(at: event.timestamp) ?? .outer
                        lastTouchRoute = nil
                        lastTouchEndedTimestamp = nil
                        dispatch(event, to: fallback)
                    } else if let route = validLastTouchRoute(at: event.timestamp) {
                        lastTouchEndedTimestamp = event.timestamp
                        dispatch(event, to: route)
                    } else {
                        lastTouchRoute = nil
                        lastTouchEndedTimestamp = nil
                        dispatch(event, to: .outer)
                    }
                }
                return
            }

            // .changed / .stationary
            if activeGesture == nil {
                resetAllGestureState()
                activeGesture = .undecided
            }
            switch activeGesture {
            case .undecided:
                pendingEvents.append(event)
                pendingAbsPrimary += absPrimary
                pendingAbsCross += absCross
                pendingSignedPrimary += signedPrimary
                resolveUndecidedIfReady(terminal: false, timestamp: event.timestamp)
            case .outer:
                nextResponder?.scrollWheel(with: event)
            case .inner:
                super.scrollWheel(with: event)
            case nil:
                nextResponder?.scrollWheel(with: event)
            }
            return
        }

        // 惯性动量阶段：仅在时间窗内承接刚结束于本视图的接触手势；
        // 无有效接触/惯性上下文的孤立惯性一律透传 `.outer`，杜绝误锁 `.inner` 与吞咽外层 `momentum.ended`。
        if momentum.contains(.began) {
            let route = validLastTouchRoute(at: event.timestamp) ?? .outer
            lastTouchRoute = nil
            lastTouchEndedTimestamp = nil
            activeMomentum = route
            lastMomentumTimestamp = event.timestamp
            dispatch(event, to: route)
            return
        }
        if momentum.contains(.ended) || momentum.contains(.cancelled) {
            let route = validActiveMomentum(at: event.timestamp)
                ?? validLastTouchRoute(at: event.timestamp)
                ?? .outer
            activeMomentum = nil
            lastMomentumTimestamp = nil
            lastTouchRoute = nil
            lastTouchEndedTimestamp = nil
            dispatch(event, to: route)
            return
        }
        let route: GestureRoute
        if let active = validActiveMomentum(at: event.timestamp) {
            route = active
        } else {
            activeMomentum = nil
            lastMomentumTimestamp = nil
            lastTouchRoute = nil
            lastTouchEndedTimestamp = nil
            route = .outer
        }
        activeMomentum = route
        lastMomentumTimestamp = event.timestamp
        dispatch(event, to: route)
    }
}
