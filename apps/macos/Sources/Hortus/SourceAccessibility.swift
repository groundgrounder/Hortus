import AppKit

extension DiagramTextView: @preconcurrency NSAccessibilityCustomRotorItemSearchDelegate {
    override func accessibilityCustomRotors() -> [NSAccessibilityCustomRotor] {
        [NSAccessibilityCustomRotor(rotorType: .heading, itemSearchDelegate: self)]
    }
    func rotor(_ rotor: NSAccessibilityCustomRotor, resultFor parameters: NSAccessibilityCustomRotor.SearchParameters) -> NSAccessibilityCustomRotor.ItemResult? {
        guard let storage = textStorage, let styling = sourceStyling else { return nil }
        let headings = styling.cachedHeadingRotorEntries(in: storage.mutableString)
        guard !headings.isEmpty else { return nil }
        let forward = parameters.searchDirection == .next
        let current = parameters.currentItem?.targetRange

        let indices: AnySequence<Int>
        if let current, current.location != NSNotFound {
            if forward {
                var low = 0, high = headings.count
                while low < high {
                    let mid = (low + high) / 2
                    if headings[mid].range.location <= current.location {
                        low = mid + 1
                    } else {
                        high = mid
                    }
                }
                indices = AnySequence(low..<headings.count)
            } else {
                var low = 0, high = headings.count
                while low < high {
                    let mid = (low + high) / 2
                    if headings[mid].range.location < current.location {
                        low = mid + 1
                    } else {
                        high = mid
                    }
                }
                let upper = low - 1
                indices = upper >= 0 ? AnySequence((0...upper).reversed()) : AnySequence(EmptyCollection())
            }
        } else {
            indices = forward
                ? AnySequence(0..<headings.count)
                : AnySequence((0..<headings.count).reversed())
        }

        let filter = parameters.filterString
        for idx in indices {
            let (range, level) = headings[idx]
            guard NSMaxRange(range) <= storage.length else { continue }
            let label = storage.mutableString.substring(with: range).trimmingCharacters(in: .whitespacesAndNewlines)
            if !filter.isEmpty && !label.localizedCaseInsensitiveContains(filter) { continue }
            let result = NSAccessibilityCustomRotor.ItemResult(targetElement: self)
            result.targetRange = range
            result.customLabel = L10n.string("Heading level %1$@, %2$@", String(level), label)
            return result
        }
        return nil
    }
}
