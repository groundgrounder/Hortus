import AppKit
import CoreText
import SwiftUI

/// 配置字体的可用性判定，区分系统默认、可用、未安装与非等宽。
enum FontAvailability: Equatable, Sendable {
    case systemDefault
    case installed
    case notInstalled
    case notMonospaced
}

/// macOS 原生统一字体解析引擎：负责系统字体一次性枚举、真等宽双门禁校验、
/// 同家族字重/斜体匹配与系统级联回退保持，以及轻量缓存与系统字体变更失效。
enum AppFonts {
    private struct FaceInfo: Sendable {
        let postScriptName: String
        let weight: Double
        let isItalic: Bool
        let isBold: Bool
        let isCondensedOrExpanded: Bool
    }

    private struct Catalog: Sendable {
        let body: [String]
        let monospaced: [String]
        let localizedNames: [String: String]
        let bodyLookup: [String: String]
        let monospacedSet: Set<String>
    }

    private struct FontCacheKey: Hashable, Sendable {
        let canonicalFamily: String
        let sizeMilli: Int
        let weightMilli: Int
        let italic: Bool
    }

    private final class CacheStore: @unchecked Sendable {
        static let shared = CacheStore()
        private let lock = NSLock()
        private var catalog: Catalog?
        private var facesByFamily: [String: [FaceInfo]] = [:]
        private var resolvedFonts: [FontCacheKey: NSFont] = [:]
        private var observer: NSObjectProtocol?

        private init() {
            let name = Notification.Name(kCTFontManagerRegisteredFontsChangedNotification as String)
            observer = NotificationCenter.default.addObserver(
                forName: name,
                object: nil,
                queue: nil
            ) { [weak self] _ in
                self?.invalidate()
            }
        }

        deinit {
            if let observer {
                NotificationCenter.default.removeObserver(observer)
            }
        }

        func invalidate() {
            lock.lock()
            catalog = nil
            facesByFamily.removeAll(keepingCapacity: false)
            resolvedFonts.removeAll(keepingCapacity: false)
            lock.unlock()
        }

        func currentCatalog() -> Catalog {
            lock.lock()
            if let existing = catalog {
                lock.unlock()
                return existing
            }
            lock.unlock()

            let built = AppFonts.scanCatalog()
            lock.lock()
            if let existing = catalog {
                lock.unlock()
                return existing
            }
            catalog = built.catalog
            for (family, faces) in built.faces {
                facesByFamily[family] = faces
            }
            lock.unlock()
            return built.catalog
        }

        func faces(for canonicalFamily: String) -> [FaceInfo] {
            lock.lock()
            if let existing = facesByFamily[canonicalFamily] {
                lock.unlock()
                return existing
            }
            lock.unlock()

            let scanned = AppFonts.scanFaces(for: canonicalFamily)
            lock.lock()
            facesByFamily[canonicalFamily] = scanned
            lock.unlock()
            return scanned
        }

        func cachedFont(for key: FontCacheKey) -> NSFont? {
            lock.lock()
            defer { lock.unlock() }
            return resolvedFonts[key]
        }

        func storeFont(_ font: NSFont, for key: FontCacheKey) {
            lock.lock()
            if resolvedFonts.count >= 512 {
                resolvedFonts.removeAll(keepingCapacity: true)
            }
            resolvedFonts[key] = font
            lock.unlock()
        }
    }

    private static let monospaceProbeChars: [UniChar] = Array("il1mW0".utf16)
    private static let maxMonospaceWidthDelta: CGFloat = 0.5

    /// 一次性扫描全系统已安装字体族，同时产出正文字体列表与真等宽字体列表。
    /// 排除 `.` 开头的系统内部隐藏字体族与私有注册的 `KaTeX_*` 数学字体族。
    static func availableFamilies() -> (body: [String], monospaced: [String]) {
        let catalog = CacheStore.shared.currentCatalog()
        return (body: catalog.body, monospaced: catalog.monospaced)
    }

    /// 一次性扫描并返回字体族列表及本地化族名映射（供设置页支持中英文搜索）。
    static func availableFamiliesWithLocalizedNames() -> (body: [String], monospaced: [String], localizedNames: [String: String]) {
        let catalog = CacheStore.shared.currentCatalog()
        return (body: catalog.body, monospaced: catalog.monospaced, localizedNames: catalog.localizedNames)
    }

    /// 全部已安装真等宽字体族（按本地化族名排序）。
    static func monospacedFamilies() -> [String] {
        CacheStore.shared.currentCatalog().monospaced
    }

    /// 清理字体缓存（系统字体变更通知触发，或供测试显式重置）。
    static func invalidateCache() {
        CacheStore.shared.invalidate()
    }

    /// 判定给定正文字体配置是否有效。
    static func bodyFontAvailability(family: String?) -> FontAvailability {
        guard let normalized = normalizedFamily(family) else { return .systemDefault }
        guard !isExcludedFamily(normalized) else { return .notInstalled }
        let catalog = CacheStore.shared.currentCatalog()
        return catalog.bodyLookup[normalized.lowercased()] != nil ? .installed : .notInstalled
    }

    /// 判定给定代码/终端等宽字体配置是否有效。
    static func monospacedFontAvailability(family: String?) -> FontAvailability {
        guard let normalized = normalizedFamily(family) else { return .systemDefault }
        guard !isExcludedFamily(normalized) else { return .notInstalled }
        let catalog = CacheStore.shared.currentCatalog()
        let key = normalized.lowercased()
        guard catalog.bodyLookup[key] != nil else { return .notInstalled }
        return catalog.monospacedSet.contains(key) ? .installed : .notMonospaced
    }

    /// 解析正文字体：优先同家族最贴近字重与斜体字面，绝不跨家族漂移；保留 CoreText 系统级联回退链。
    static func bodyFont(
        family: String?,
        size: CGFloat,
        weight: NSFont.Weight = .regular,
        italic: Bool = false
    ) -> NSFont {
        guard let normalized = normalizedFamily(family), !isExcludedFamily(normalized) else {
            return systemBodyFont(size: size, weight: weight, italic: italic)
        }
        let catalog = CacheStore.shared.currentCatalog()
        guard let canonical = catalog.bodyLookup[normalized.lowercased()] else {
            return systemBodyFont(size: size, weight: weight, italic: italic)
        }
        if let resolved = resolveInstalledFont(canonicalFamily: canonical, size: size, weight: weight, italic: italic) {
            return resolved
        }
        return systemBodyFont(size: size, weight: weight, italic: italic)
    }

    /// 解析代码字体：必须同时满足 `.traitMonoSpace` 与 ASCII 实测等宽校验，否则回退 SF Mono。
    static func codeFont(
        family: String?,
        size: CGFloat,
        weight: NSFont.Weight = .regular,
        italic: Bool = false
    ) -> NSFont {
        guard let normalized = normalizedFamily(family), !isExcludedFamily(normalized) else {
            return systemCodeFont(size: size, weight: weight, italic: italic)
        }
        let catalog = CacheStore.shared.currentCatalog()
        let key = normalized.lowercased()
        guard catalog.monospacedSet.contains(key), let canonical = catalog.bodyLookup[key] else {
            return systemCodeFont(size: size, weight: weight, italic: italic)
        }
        if let resolved = resolveInstalledFont(canonicalFamily: canonical, size: size, weight: weight, italic: italic) {
            return resolved
        }
        return systemCodeFont(size: size, weight: weight, italic: italic)
    }

    /// 若指定家族已安装且通过真等宽校验则返回常规字体，否则返回 `nil`（供 `TerminalFonts` 兼容委托）。
    static func installedMonospacedFont(family: String, size: CGFloat) -> NSFont? {
        guard let normalized = normalizedFamily(family), !isExcludedFamily(normalized) else { return nil }
        let catalog = CacheStore.shared.currentCatalog()
        let key = normalized.lowercased()
        guard catalog.monospacedSet.contains(key), let canonical = catalog.bodyLookup[key] else { return nil }
        return resolveInstalledFont(canonicalFamily: canonical, size: size, weight: .regular, italic: false)
    }

    /// 精确判断字体是否具有真实斜体特征，供样式层决定是否施加合成倾斜 `.obliqueness`。
    static func hasItalicTrait(_ font: NSFont) -> Bool {
        CTFontGetSymbolicTraits(font as CTFont).contains(.traitItalic)
    }

    /// SwiftUI 视图消费的正文字体（直接包装解析后的 CoreText 字体，保留系统级联回退）。
    static func bodySwiftUIFont(
        family: String?,
        size: CGFloat,
        weight: NSFont.Weight = .regular,
        italic: Bool = false
    ) -> Font {
        Font(bodyFont(family: family, size: size, weight: weight, italic: italic) as CTFont)
    }

    /// SwiftUI 视图消费的代码/等宽字体（直接包装解析后的 CoreText 字体，保留系统级联回退）。
    static func codeSwiftUIFont(
        family: String?,
        size: CGFloat,
        weight: NSFont.Weight = .regular,
        italic: Bool = false
    ) -> Font {
        Font(codeFont(family: family, size: size, weight: weight, italic: italic) as CTFont)
    }

    // MARK: - 内部扫描与匹配

    private static func normalizedFamily(_ raw: String?) -> String? {
        guard let raw else { return nil }
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? nil : trimmed
    }

    private static func isExcludedFamily(_ family: String) -> Bool {
        if family.isEmpty || family.hasPrefix(".") { return true }
        return family.lowercased().hasPrefix("katex_")
    }

    private static func scanCatalog() -> (catalog: Catalog, faces: [String: [FaceInfo]]) {
        let rawFamilies = CTFontManagerCopyAvailableFontFamilyNames() as? [String] ?? []
        var seen = Set<String>()
        var uniqueFamilies: [String] = []
        uniqueFamilies.reserveCapacity(rawFamilies.count)
        for family in rawFamilies {
            guard !isExcludedFamily(family) else { continue }
            let key = family.lowercased()
            if seen.insert(key).inserted {
                uniqueFamilies.append(family)
            }
        }
        uniqueFamilies.sort { $0.localizedStandardCompare($1) == .orderedAscending }

        var bodyLookup: [String: String] = [:]
        bodyLookup.reserveCapacity(uniqueFamilies.count)
        var localizedNames: [String: String] = [:]
        localizedNames.reserveCapacity(uniqueFamilies.count)
        var monospaced: [String] = []
        var monospacedSet = Set<String>()
        var facesMap: [String: [FaceInfo]] = [:]

        for family in uniqueFamilies {
            let key = family.lowercased()
            bodyLookup[key] = family

            let descriptor = CTFontDescriptorCreateWithAttributes(
                [kCTFontFamilyNameAttribute: family] as CFDictionary
            )
            let sampleFont = CTFontCreateWithFontDescriptor(descriptor, 15, nil)
            if let localized = CTFontCopyLocalizedName(sampleFont, kCTFontFamilyNameKey, nil) as String?,
               !localized.isEmpty {
                localizedNames[family] = localized
            } else {
                localizedNames[family] = family
            }

            let actualFamily = CTFontCopyFamilyName(sampleFont) as String
            let matchesFamily = actualFamily.caseInsensitiveCompare(family) == .orderedSame
            let traits = CTFontGetSymbolicTraits(sampleFont)
            if matchesFamily && traits.contains(.traitMonoSpace) {
                let faces = scanFaces(for: family)
                facesMap[family] = faces
                let probeFont = regularProbeFont(for: family, faces: faces) ?? sampleFont
                if isTrueMonospaced(ctFont: probeFont, expectedFamily: family) {
                    monospaced.append(family)
                    monospacedSet.insert(key)
                }
            }
        }

        let catalog = Catalog(
            body: uniqueFamilies,
            monospaced: monospaced,
            localizedNames: localizedNames,
            bodyLookup: bodyLookup,
            monospacedSet: monospacedSet
        )
        return (catalog, facesMap)
    }

    private static func scanFaces(for canonicalFamily: String) -> [FaceInfo] {
        let descriptor = CTFontDescriptorCreateWithAttributes(
            [kCTFontFamilyNameAttribute: canonicalFamily] as CFDictionary
        )
        guard let matched = CTFontDescriptorCreateMatchingFontDescriptors(descriptor, nil) as? [CTFontDescriptor] else {
            return []
        }
        var faces: [FaceInfo] = []
        var seenPS = Set<String>()
        for item in matched {
            guard let fam = CTFontDescriptorCopyAttribute(item, kCTFontFamilyNameAttribute) as? String,
                  fam.caseInsensitiveCompare(canonicalFamily) == .orderedSame,
                  let psName = CTFontDescriptorCopyAttribute(item, kCTFontNameAttribute) as? String,
                  !psName.isEmpty,
                  seenPS.insert(psName).inserted else {
                continue
            }
            let traits = CTFontDescriptorCopyAttribute(item, kCTFontTraitsAttribute) as? [CFString: Any] ?? [:]
            let symbolic = CTFontSymbolicTraits(rawValue: (traits[kCTFontSymbolicTrait] as? NSNumber)?.uint32Value ?? 0)
            let weight = (traits[kCTFontWeightTrait] as? NSNumber)?.doubleValue ?? 0.0
            faces.append(FaceInfo(
                postScriptName: psName,
                weight: weight,
                isItalic: symbolic.contains(.traitItalic),
                isBold: symbolic.contains(.traitBold),
                isCondensedOrExpanded: symbolic.contains(.traitCondensed) || symbolic.contains(.traitExpanded)
            ))
        }
        return faces
    }

    private static func regularProbeFont(for canonicalFamily: String, faces: [FaceInfo]) -> CTFont? {
        guard let face = selectFace(from: faces, weight: .regular, italic: false) else { return nil }
        let desc = CTFontDescriptorCreateWithAttributes(
            [kCTFontNameAttribute: face.postScriptName] as CFDictionary
        )
        return CTFontCreateWithFontDescriptor(desc, 15, nil)
    }

    private static func isTrueMonospaced(ctFont: CTFont, expectedFamily: String) -> Bool {
        let actualFamily = CTFontCopyFamilyName(ctFont) as String
        guard actualFamily.caseInsensitiveCompare(expectedFamily) == .orderedSame else { return false }
        guard CTFontGetSymbolicTraits(ctFont).contains(.traitMonoSpace) else { return false }

        var chars = monospaceProbeChars
        var glyphs = [CGGlyph](repeating: 0, count: chars.count)
        guard CTFontGetGlyphsForCharacters(ctFont, &chars, &glyphs, chars.count),
              glyphs.allSatisfy({ $0 != 0 }) else {
            return false
        }
        var advances = [CGSize](repeating: .zero, count: chars.count)
        CTFontGetAdvancesForGlyphs(ctFont, .horizontal, &glyphs, &advances, chars.count)
        let widths = advances.map(\.width)
        guard let minWidth = widths.min(), let maxWidth = widths.max(), minWidth > 0 else {
            return false
        }
        return (maxWidth - minWidth) <= maxMonospaceWidthDelta
    }

    private static func resolveInstalledFont(
        canonicalFamily: String,
        size: CGFloat,
        weight: NSFont.Weight,
        italic: Bool
    ) -> NSFont? {
        let key = FontCacheKey(
            canonicalFamily: canonicalFamily,
            sizeMilli: Int((size * 1000).rounded()),
            weightMilli: Int((Double(weight.rawValue) * 1000).rounded()),
            italic: italic
        )
        if let cached = CacheStore.shared.cachedFont(for: key) {
            return cached
        }
        let faces = CacheStore.shared.faces(for: canonicalFamily)
        guard let chosen = selectFace(from: faces, weight: weight, italic: italic) else {
            return nil
        }
        let descriptor = CTFontDescriptorCreateWithAttributes(
            [kCTFontNameAttribute: chosen.postScriptName] as CFDictionary
        )
        let ctFont = CTFontCreateWithFontDescriptor(descriptor, size, nil)
        let actualFamily = CTFontCopyFamilyName(ctFont) as String
        guard actualFamily.caseInsensitiveCompare(canonicalFamily) == .orderedSame else {
            return nil
        }
        let font = ctFont as NSFont
        CacheStore.shared.storeFont(font, for: key)
        return font
    }

    private static func selectFace(
        from faces: [FaceInfo],
        weight: NSFont.Weight,
        italic: Bool
    ) -> FaceInfo? {
        guard !faces.isEmpty else { return nil }
        let normalWidth = faces.filter { !$0.isCondensedOrExpanded }
        let widthPool = normalWidth.isEmpty ? faces : normalWidth

        let nonItalicPool = widthPool.filter { !$0.isItalic }
        let uprightCandidates = nonItalicPool.isEmpty ? widthPool : nonItalicPool
        let bestUpright = pickClosestWeight(from: uprightCandidates, target: weight)

        guard italic else { return bestUpright }

        let italicPool = widthPool.filter(\.isItalic)
        guard !italicPool.isEmpty else {
            // 无真实斜体字面（如常见中文字体）：保留同家族本体，由样式层统一施加合成倾斜。
            return bestUpright
        }

        let targetIsHeavy = weight.rawValue >= NSFont.Weight.semibold.rawValue
        if targetIsHeavy, bestUpright?.isBold == true {
            let boldItalics = italicPool.filter { $0.isBold || $0.weight >= 0.25 }
            if let matchedBoldItalic = pickClosestWeight(from: boldItalics, target: weight) {
                return matchedBoldItalic
            }
            // 仅有 Regular Italic 与 Bold 而无 Bold Italic 时，保留粗体本体并交由样式层加斜。
            return bestUpright
        }
        return pickClosestWeight(from: italicPool, target: weight) ?? bestUpright
    }

    private static func pickClosestWeight(from candidates: [FaceInfo], target: NSFont.Weight) -> FaceInfo? {
        guard !candidates.isEmpty else { return nil }
        let targetValue = Double(target.rawValue)

        if target == .medium {
            let mediumBand = candidates.filter { $0.weight >= 0.05 && $0.weight <= 0.32 }
            if !mediumBand.isEmpty {
                return mediumBand.min { lhs, rhs in
                    let dl = abs(lhs.weight - targetValue)
                    let dr = abs(rhs.weight - targetValue)
                    if abs(dl - dr) > 0.001 { return dl < dr }
                    return lhs.postScriptName < rhs.postScriptName
                }
            }
            let regularBand = candidates.filter { abs($0.weight) <= 0.05 && !$0.isBold }
            if !regularBand.isEmpty {
                return regularBand.min { lhs, rhs in
                    let dl = abs(lhs.weight)
                    let dr = abs(rhs.weight)
                    if abs(dl - dr) > 0.001 { return dl < dr }
                    return lhs.postScriptName < rhs.postScriptName
                }
            }
        }

        let preferBold = target.rawValue >= NSFont.Weight.semibold.rawValue
        return candidates.min { lhs, rhs in
            let dl = abs(lhs.weight - targetValue)
            let dr = abs(rhs.weight - targetValue)
            if abs(dl - dr) > 0.001 { return dl < dr }
            if preferBold && lhs.isBold != rhs.isBold { return lhs.isBold }
            if !preferBold && lhs.isBold != rhs.isBold { return !lhs.isBold }
            return lhs.postScriptName < rhs.postScriptName
        }
    }

    private static func systemBodyFont(size: CGFloat, weight: NSFont.Weight, italic: Bool) -> NSFont {
        let base = NSFont.systemFont(ofSize: size, weight: weight)
        guard italic else { return base }
        return convertSystemItalic(base)
    }

    private static func systemCodeFont(size: CGFloat, weight: NSFont.Weight, italic: Bool) -> NSFont {
        let base = NSFont.monospacedSystemFont(ofSize: size, weight: weight)
        guard italic else { return base }
        return convertSystemItalic(base)
    }

    private static func convertSystemItalic(_ base: NSFont) -> NSFont {
        if let italic = CTFontCreateCopyWithSymbolicTraits(base as CTFont, 0, nil, .traitItalic, .traitItalic) {
            return italic as NSFont
        }
        return base
    }
}
