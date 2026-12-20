import Observation
import Foundation

/// AppKit 几何通知只请求刷新。模型变化后才重新订阅，避免每帧叠加一次性观察者。
@MainActor
final class ObservationBridge {
    private let read: @MainActor () -> Void
    private let sync: @MainActor () -> Void
    private var needsSync = false
    private var observing = false

    init(read: @escaping @MainActor () -> Void, sync: @escaping @MainActor () -> Void) {
        self.read = read
        self.sync = sync
    }

    func request() {
        guard !needsSync else { return }
        needsSync = true
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            needsSync = false
            if !observing {
                observing = true
                withObservationTracking {
                    read()
                } onChange: { [weak self] in
                    // 所有订阅的属性均属于主线程模型，回调发生在 willSet。
                    MainActor.assumeIsolated {
                        self?.observing = false
                        self?.request()
                    }
                }
            }
            sync()
        }
    }
}
