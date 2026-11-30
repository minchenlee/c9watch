// Offscreen render of the widget content, for review screenshots without
// Xcode or installing the widget. Not a WidgetKit capture: the system adds
// its own corner mask, shadow and (on the desktop) may desaturate colors.
//
//   sh macos-widget/Preview/render.sh <output-dir>
import AppKit
import SwiftUI

@main
struct RenderWidgetPreviews {
    @MainActor
    static func main() throws {
        let args = CommandLine.arguments
        guard args.count == 4 else {
            fatalError("usage: render <fonts-dir> <fixture.json> <output-dir>")
        }
        let fonts = URL(fileURLWithPath: args[1])
        let fixture = URL(fileURLWithPath: args[2])
        let output = URL(fileURLWithPath: args[3])
        try FileManager.default.createDirectory(at: output, withIntermediateDirectories: true)

        let failed = ThemeFont.register(directory: fonts)
        precondition(failed.isEmpty, "font files failed to register: \(failed)")
        for name in [ThemeFont.pixelName, "GeistMono-Regular", "GeistMono-Medium", "GeistMono-Bold",
                     "Geist-Regular", "Geist-SemiBold"] {
            precondition(NSFont(name: name, size: 12) != nil, "font not resolved: \(name)")
            print("font ok: \(name)")
        }

        // Contract check: the fixture the Rust test checks must decode here.
        let fromApp = try JSONDecoder().decode(C9WatchSnapshot.self, from: Data(contentsOf: fixture))
        precondition(fromApp.statusKind == .working && fromApp.hasSession, "fixture decoded wrong")
        print("fixture ok: \(fromApp.title) / \(fromApp.status)")

        var approval = C9WatchSnapshot.placeholder
        approval.title = "Ship the release notes for v0.12"
        approval.status = "Approval: Bash"
        approval.statusKind = .permission
        approval.latestMessage = "Run `git tag v0.12.1 && git push --tags`?"
        approval.workingCount = 3
        approval.approvalCount = 1
        approval.waitingCount = 2

        let states: [(String, C9WatchSnapshot)] = [
            ("working", .placeholder),
            ("approval", approval),
            ("empty", .empty),
        ]
        let sizes: [(String, WidgetSize, CGSize)] = [
            ("small", .small, CGSize(width: 170, height: 170)),
            ("medium", .medium, CGSize(width: 364, height: 170)),
            ("large", .large, CGSize(width: 364, height: 382)),
        ]
        // Stand-in wallpapers. ImageRenderer draws no material blur, so the
        // widget shows the tint straight over the wallpaper: a worst case
        // for contrast, not what the desktop looks like.
        let schemes: [(String, ColorScheme, LinearGradient)] = [
            ("light", .light, LinearGradient(
                colors: [Color(white: 0.98), Color(red: 0.70, green: 0.82, blue: 0.98)],
                startPoint: .topLeading, endPoint: .bottomTrailing)),
            ("dark", .dark, LinearGradient(
                colors: [Color(red: 0.10, green: 0.12, blue: 0.22), Color(red: 0.30, green: 0.16, blue: 0.36)],
                startPoint: .topLeading, endPoint: .bottomTrailing)),
        ]

        for (stateName, snapshot) in states {
            for (sizeName, size, frame) in sizes {
                for (schemeName, scheme, desktop) in schemes {
                    let view = WidgetContent(snapshot: snapshot, size: size)
                        .environment(\.colorScheme, .dark)  // as C9WatchWidgetView pins it
                        .frame(width: frame.width, height: frame.height)
                        .background(GlassBackground())
                        .clipShape(RoundedRectangle(cornerRadius: 20, style: .continuous))
                        .padding(24)
                        .background(desktop)
                        .environment(\.colorScheme, scheme)
                    let renderer = ImageRenderer(content: view)
                    renderer.scale = 2
                    guard let image = renderer.cgImage else { fatalError("render failed") }
                    let rep = NSBitmapImageRep(cgImage: image)
                    let url = output.appendingPathComponent("widget-\(sizeName)-\(stateName)-\(schemeName).png")
                    try rep.representation(using: .png, properties: [:])!.write(to: url)
                    print("wrote \(url.path)")
                }
            }
        }
    }
}
