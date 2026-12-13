import AppKit

/// 终端字体解析：配置只存字体族名；未安装或非等宽时回退 SF Mono。
/// 字体族枚举可能较慢，调用方放在后台任务中，主线程只解析单个已知名字。
enum TerminalFonts {
    /// 安装的真等宽字体族，按本地化族名排序。
    static func monospacedFamilies() -> [String] {
        AppFonts.monospacedFamilies()
    }

    /// 已安装且通过真等宽校验则返回对应字体族的常规字体；否则返回 SF Mono。
    static func font(family: String?, size: CGFloat) -> NSFont {
        AppFonts.codeFont(family: family, size: size, weight: .regular, italic: false)
    }

    static func installedFont(family: String, size: CGFloat) -> NSFont? {
        AppFonts.installedMonospacedFont(family: family, size: size)
    }
}
