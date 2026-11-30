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
        let schemes: [(String, ColorScheme, Color)] = [
            ("light", .light, Color(white: 0.92)),
            ("dark", .dark, Color(white: 0.11)),
        ]

        for (stateName, snapshot) in states {
            for (sizeName, size, frame) in sizes {
                for (schemeName, scheme, desktop) in schemes {
                    let view = WidgetContent(snapshot: snapshot, size: size)
                        .environment(\.colorScheme, .dark)  // as C9WatchWidgetView pins it
                        .frame(width: frame.width, height: frame.height)
                        .background(Theme.bgBase)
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
