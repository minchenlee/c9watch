import CoreText
import SwiftUI

/// Classic ("Vercel Noir") tokens from `src/app.css`. Classic is dark-only,
/// so the widget uses these values in light and dark appearance alike.
enum Theme {
    // Backgrounds
    static let bgBase = Color(hex: 0x000000)
    static let bgElevated = Color(hex: 0x0A0A0A)
    static let bgCard = Color(hex: 0x111111)

    // Text
    static let textPrimary = Color(hex: 0xFFFFFF)
    static let textSecondary = Color(hex: 0x888888)
    static let textMuted = Color(hex: 0x666666)

    // Status
    static let statusWorking = Color(hex: 0x7928CA)
    static let statusPermission = Color(hex: 0xFF6600)
    static let statusInput = Color(hex: 0x00FF88)

    // Accents (provider badges, ProviderBadge.svelte)
    static let accentBlue = Color(hex: 0x0070F3)
    static let accentGreen = Color(hex: 0x00FF88)
    static let accentAmber = Color(hex: 0xFF6600)
    static let accentPurple = Color(hex: 0x7928CA)
    static let accentPink = Color(hex: 0xFF69B4)

    // Glass background (widget only; the app stays solid black).
    /// Black over the system material. Keeps Classic's white and gray text
    /// readable when the material shows a bright wallpaper or light mode.
    static let glassTint = Color.black.opacity(0.8)
    /// Inner panels: --bg-card at half opacity, so the glass shows through.
    /// A white lift would lower text contrast over a bright wallpaper.
    static let glassPanel = Color(hex: 0x111111).opacity(0.5)

    // Borders
    static let borderDefault = Color(hex: 0x333333)
    static let borderMuted = Color(hex: 0x222222)

    // Spacing (--space-*)
    static let spaceXS: CGFloat = 4
    static let spaceSM: CGFloat = 8
    static let spaceMD: CGFloat = 12
    static let spaceLG: CGFloat = 16

    /// `getSessionStatusColor` in `src/lib/status-utils.ts`.
    static func statusColor(_ kind: StatusKind) -> Color {
        switch kind {
        case .working, .connecting: return statusWorking
        case .permission: return statusPermission
        case .input: return statusInput
        case .none: return textMuted
        }
    }

    /// `.provider-badge` colors in `ProviderBadge.svelte`, keyed by label.
    static func providerColor(_ label: String) -> Color {
        switch label {
        case "CODEX": return accentBlue
        case "CURSOR": return accentPurple
        case "PI": return accentGreen
        case "OPENCODE": return accentPink
        case "CLAUDE CODE": return accentAmber
        case "REPORTED": return textSecondary
        default: return textMuted
        }
    }
}

/// `--font-pixel`, `--font-mono`, `--font-sans`. The Geist files are copied
/// from `static/fonts` into the extension bundle and registered on first use.
enum ThemeFont {
    static let pixelName = "GeistPixel-Square"
    static let monoName = "GeistMono"
    static let sansName = "Geist"

    private static let files = [
        "GeistPixel-Square.woff2",
        "GeistMono-Variable.woff2",
        "Geist-Variable.woff2",
    ]

    /// Register the bundled fonts once per process. Returns the files that
    /// failed so callers (tests, the render harness) can report them.
    @discardableResult
    static func register(from bundle: Bundle = .main, directory: URL? = nil) -> [String] {
        lock.lock()
        defer { lock.unlock() }
        if registered { return [] }
        registered = true
        var failed: [String] = []
        for file in files {
            let url = directory?.appendingPathComponent(file)
                ?? bundle.url(forResource: file, withExtension: nil)
            guard let url else {
                failed.append(file)
                continue
            }
            var error: Unmanaged<CFError>?
            if !CTFontManagerRegisterFontsForURL(url as CFURL, .process, &error) {
                failed.append(file)
            }
        }
        return failed
    }

    nonisolated(unsafe) private static var registered = false
    private static let lock = NSLock()

    static func pixel(_ size: CGFloat) -> Font {
        .custom(pixelName, fixedSize: size)
    }

    static func mono(_ size: CGFloat, _ weight: Font.Weight = .regular) -> Font {
        .custom(monoName + "-" + suffix(weight), fixedSize: size)
    }

    static func sans(_ size: CGFloat, _ weight: Font.Weight = .regular) -> Font {
        .custom(sansName + "-" + suffix(weight), fixedSize: size)
    }

    private static func suffix(_ weight: Font.Weight) -> String {
        switch weight {
        case .medium: return "Medium"
        case .semibold: return "SemiBold"
        case .bold: return "Bold"
        default: return "Regular"
        }
    }
}

extension Color {
    init(hex: UInt32) {
        self.init(
            .sRGB,
            red: Double((hex >> 16) & 0xFF) / 255,
            green: Double((hex >> 8) & 0xFF) / 255,
            blue: Double(hex & 0xFF) / 255,
            opacity: 1
        )
    }
}

extension View {
    /// `letter-spacing: <em>em` at a given font size.
    func letterSpacing(_ em: CGFloat, size: CGFloat) -> some View {
        tracking(em * size)
    }
}
