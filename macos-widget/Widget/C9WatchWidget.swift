import OSLog
import SwiftUI
import WidgetKit

private let appGroup = "group.com.minchenlee.c9watch"
private let snapshotFile = "widget.json"
private let localSnapshotDirectory = "c9watch"
private let widgetLogger = Logger(subsystem: "com.minchenlee.c9watch.widget", category: "snapshot")

struct C9WatchEntry: TimelineEntry {
    let date: Date
    let snapshot: C9WatchSnapshot
}

struct C9WatchProvider: TimelineProvider {
    func placeholder(in context: Context) -> C9WatchEntry {
        C9WatchEntry(date: .now, snapshot: .placeholder)
    }

    func getSnapshot(in context: Context, completion: @escaping (C9WatchEntry) -> Void) {
        let snapshot = context.isPreview ? .placeholder : readSnapshot()
        completion(C9WatchEntry(date: .now, snapshot: snapshot))
    }

    func getTimeline(in context: Context, completion: @escaping (Timeline<C9WatchEntry>) -> Void) {
        let entry = C9WatchEntry(date: .now, snapshot: readSnapshot())
        // WidgetKit applies its own refresh budget; this is a request, not a
        // guarantee, so the widget can lag the app by a few minutes.
        completion(Timeline(entries: [entry], policy: .after(.now.addingTimeInterval(15))))
    }

    private func readSnapshot() -> C9WatchSnapshot {
        for url in snapshotURLs() {
            guard let data = try? Data(contentsOf: url) else { continue }
            guard let snapshot = try? JSONDecoder().decode(C9WatchSnapshot.self, from: data) else {
                widgetLogger.error("Unable to decode snapshot file: \(url.path, privacy: .public)")
                continue
            }
            return snapshot
        }
        widgetLogger.error("Unable to read snapshot from App Group or local widget container")
        return .empty
    }

    private func snapshotURLs() -> [URL] {
        var urls: [URL] = []
        if let container = FileManager.default.containerURL(
            forSecurityApplicationGroupIdentifier: appGroup
        ) {
            urls.append(container.appendingPathComponent(snapshotFile))
        } else {
            widgetLogger.error("Unable to resolve app-group container: \(appGroup, privacy: .public)")
        }
        if let applicationSupport = FileManager.default.urls(
            for: .applicationSupportDirectory,
            in: .userDomainMask
        ).first {
            urls.append(
                applicationSupport
                    .appendingPathComponent(localSnapshotDirectory, isDirectory: true)
                    .appendingPathComponent(snapshotFile)
            )
        }
        return urls
    }
}

/// WidgetKit wrapper: registers the Geist fonts, sets the frosted-glass
/// background and pins dark appearance (Classic has no light theme).
struct C9WatchWidgetView: View {
    let entry: C9WatchEntry
    @Environment(\.widgetFamily) private var family

    init(entry: C9WatchEntry) {
        self.entry = entry
        ThemeFont.register()
    }

    private var size: WidgetSize {
        switch family {
        case .systemSmall: return .small
        case .systemLarge: return .large
        default: return .medium
        }
    }

    var body: some View {
        WidgetContent(snapshot: entry.snapshot, size: size)
            .environment(\.colorScheme, .dark)
            .containerBackground(for: .widget) {
                GlassBackground()
            }
    }
}

struct C9WatchWidget: Widget {
    let kind = "C9WatchWidget"

    var body: some WidgetConfiguration {
        StaticConfiguration(kind: kind, provider: C9WatchProvider()) { entry in
            C9WatchWidgetView(entry: entry)
        }
        .configurationDisplayName("c9watch sessions")
        .description("The session that needs you most, and how many are working, waiting or need approval.")
        .supportedFamilies([.systemSmall, .systemMedium, .systemLarge])
        .contentMarginsDisabled()
    }
}

@main
struct C9WatchWidgetBundle: WidgetBundle {
    var body: some Widget {
        C9WatchWidget()
    }
}
