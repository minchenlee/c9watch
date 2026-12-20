import SwiftUI

enum WidgetSize {
    case small, medium, large
}

/// The widget's content. Plain SwiftUI (no WidgetKit), so the same view can be
/// rendered offscreen by `macos-widget/Preview/render.swift`.
/// Styles follow `SessionCard.svelte` and `StatusBar.svelte`.
struct WidgetContent: View {
    let snapshot: C9WatchSnapshot
    let size: WidgetSize

    private var statusColor: Color { Theme.statusColor(snapshot.statusKind) }

    var body: some View {
        Group {
            switch size {
            case .small: small
            case .medium: medium
            case .large: large
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }

    // MARK: Layouts

    private var small: some View {
        VStack(alignment: .leading, spacing: Theme.spaceSM) {
            header
            if snapshot.hasSession {
                ProviderBadge(label: snapshot.provider)
                title(lines: 3)
                Spacer(minLength: 0)
                statusLabel
                projectLabel
            } else {
                emptyState
            }
        }
        .padding(Theme.spaceLG)
    }

    private var medium: some View {
        HStack(alignment: .top, spacing: 0) {
            VStack(alignment: .leading, spacing: Theme.spaceSM) {
                header
                if snapshot.hasSession {
                    HStack(spacing: Theme.spaceXS) {
                        ProviderBadge(label: snapshot.provider)
                        projectLabel
                    }
                    title(lines: 2)
                    preview(lines: 1)
                    Spacer(minLength: 0)
                    statusLabel
                } else {
                    emptyState
                }
            }
            .padding(Theme.spaceLG)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)

            Rectangle()
                .fill(Theme.borderDefault)
                .frame(width: 1)

            legend(vertical: true)
                .padding(Theme.spaceLG)
                .frame(width: 128, alignment: .topLeading)
        }
    }

    private var large: some View {
        VStack(alignment: .leading, spacing: Theme.spaceMD) {
            header
            if snapshot.hasSession {
                VStack(alignment: .leading, spacing: Theme.spaceSM) {
                    HStack(spacing: Theme.spaceXS) {
                        ProviderBadge(label: snapshot.provider)
                        projectLabel
                    }
                    title(lines: 2)
                    statusLabel
                    preview(lines: 3)
                }
                .padding(Theme.spaceLG)
                .frame(maxWidth: .infinity, alignment: .topLeading)
                .background(Theme.glassPanel)
                .overlay(Rectangle().stroke(Theme.borderDefault, lineWidth: 1))
            } else {
                emptyState
                    .frame(maxWidth: .infinity, minHeight: 120)
                    .background(Theme.glassPanel)
                    .overlay(Rectangle().stroke(Theme.borderDefault, lineWidth: 1))
            }
            Spacer(minLength: 0)
            VStack(alignment: .leading, spacing: Theme.spaceMD) {
                StatusGrid(snapshot: snapshot)
                legend(vertical: false)
            }
            .padding(Theme.spaceLG)
            .background(Theme.glassPanel)
            .overlay(Rectangle().stroke(Theme.borderDefault, lineWidth: 1))
        }
        .padding(Theme.spaceLG)
    }

    // MARK: Parts

    /// App name in the pixel font, and the session total on the right.
    private var header: some View {
        HStack(alignment: .firstTextBaseline, spacing: Theme.spaceSM) {
            Text("C9WATCH")
                .font(ThemeFont.pixel(13))
                .letterSpacing(0.1, size: 13)
                .foregroundStyle(Theme.textPrimary)
            Spacer(minLength: 0)
            Text("\(snapshot.totalCount)")
                .font(ThemeFont.pixel(13))
                .foregroundStyle(Theme.textSecondary)
                .accessibilityLabel("\(snapshot.totalCount) sessions")
        }
    }

    /// `.card-main-title`: sans 15px, 600, 0.05em.
    private func title(lines: Int) -> some View {
        Text(snapshot.title)
            .font(ThemeFont.sans(size == .small ? 14 : 15, .semibold))
            .letterSpacing(0.05, size: 15)
            .foregroundStyle(Theme.textPrimary)
            .lineLimit(lines)
            .fixedSize(horizontal: false, vertical: true)
    }

    /// `.task-preview`: 14px (13px narrow), text-secondary.
    private func preview(lines: Int) -> some View {
        Text(snapshot.latestMessage)
            .font(ThemeFont.sans(13))
            .foregroundStyle(Theme.textSecondary)
            .lineLimit(lines)
    }

    /// `.status-label`: mono 12px, 500, uppercase, 0.1em, in the status color.
    /// The square dot repeats `.legend-item .dot`; the text alone still names
    /// the state when macOS draws the widget without color.
    private var statusLabel: some View {
        HStack(spacing: Theme.spaceSM) {
            Rectangle()
                .fill(statusColor)
                .frame(width: 8, height: 8)
            Text(snapshot.status.uppercased())
                .font(ThemeFont.mono(size == .small ? 11 : 12, .medium))
                .letterSpacing(0.1, size: 12)
                .foregroundStyle(statusColor)
                .lineLimit(1)
        }
    }

    /// `.session-name-badge`-like muted mono label for the project folder.
    private var projectLabel: some View {
        Text(snapshot.project.isEmpty ? "—" : snapshot.project)
            .font(ThemeFont.mono(11))
            .foregroundStyle(Theme.textMuted)
            .lineLimit(1)
            .truncationMode(.middle)
    }

    /// `.state-msg`: mono 13px, uppercase, text-muted, centered.
    private var emptyState: some View {
        VStack(spacing: Theme.spaceSM) {
            Spacer(minLength: 0)
            Text(snapshot.title.uppercased())
                .font(ThemeFont.mono(size == .small ? 11 : 13))
                .letterSpacing(0.1, size: 13)
                .foregroundStyle(Theme.textMuted)
                .multilineTextAlignment(.center)
            Spacer(minLength: 0)
        }
        .frame(maxWidth: .infinity)
    }

    /// `StatusBar.svelte` legend: square dot, mono label, pixel count.
    @ViewBuilder
    private func legend(vertical: Bool) -> some View {
        let items = [
            LegendItem(label: "WORKING", count: snapshot.workingCount, color: Theme.statusWorking),
            LegendItem(label: "APPROVAL", count: snapshot.approvalCount, color: Theme.statusPermission),
            LegendItem(label: "WAITING", count: snapshot.waitingCount, color: Theme.statusInput),
        ]
        if vertical {
            VStack(alignment: .leading, spacing: Theme.spaceMD) {
                ForEach(items, id: \.label) { $0 }
            }
        } else {
            HStack(spacing: Theme.spaceLG) {
                ForEach(items, id: \.label) { $0 }
            }
        }
    }
}

/// `.provider-badge`: mono 8px bold, 1px border, in `Theme.providerColor`.
struct ProviderBadge: View {
    let label: String

    var body: some View {
        let color = Theme.providerColor(label)
        Text(label)
            .font(ThemeFont.mono(9, .bold))
            .letterSpacing(0.08, size: 9)
            .foregroundStyle(color)
            .lineLimit(1)
            .padding(.horizontal, 6)
            .frame(height: 18)
            .background(Theme.bgElevated)
            .overlay(Rectangle().stroke(color.opacity(0.55), lineWidth: 1))
    }
}

struct LegendItem: View {
    let label: String
    let count: Int
    let color: Color

    var body: some View {
        HStack(spacing: Theme.spaceSM) {
            Rectangle()
                .fill(color)
                .frame(width: 8, height: 8)
            Text(label)
                .font(ThemeFont.mono(10))
                .letterSpacing(0.1, size: 10)
                .foregroundStyle(Theme.textSecondary)
            Text("\(count)")
                .font(ThemeFont.pixel(16))
                .foregroundStyle(Theme.textPrimary)
        }
    }
}

/// `StatusBar.svelte` progress track: every block is filled, split between
/// working, approval and waiting by share (largest remainder), in that order.
struct StatusGrid: View {
    let snapshot: C9WatchSnapshot
    var columns = 30

    static func blocks(counts: [Int], columns: Int) -> [Int] {
        let total = counts.reduce(0, +)
        guard total > 0 else { return counts.map { _ in 0 } }
        let shares = counts.map { Double($0) / Double(total) * Double(columns) }
        var result = shares.map { Int($0.rounded(.down)) }
        var remainders = zip(shares, result).map { $0 - Double($1) }
        var allocated = result.reduce(0, +)
        while allocated < columns {
            guard let index = remainders.indices.max(by: { remainders[$0] < remainders[$1] }),
                  remainders[index] >= 0 else { break }
            result[index] += 1
            remainders[index] = -1
            allocated += 1
        }
        return result
    }

    var body: some View {
        let counts = [snapshot.workingCount, snapshot.approvalCount, snapshot.waitingCount]
        let colors = [Theme.statusWorking, Theme.statusPermission, Theme.statusInput]
        let split = Self.blocks(counts: counts, columns: columns)
        let cells = zip(split, colors).flatMap { Array(repeating: $1, count: $0) }
        HStack(spacing: 2) {
            ForEach(0..<columns, id: \.self) { index in
                Rectangle()
                    .fill(index < cells.count ? cells[index] : Color.white.opacity(0.05))
            }
        }
        .frame(height: 10)
        .padding(3)
        .overlay(Rectangle().stroke(Theme.borderDefault, lineWidth: 1))
        .opacity(snapshot.totalCount == 0 ? 0.5 : 1)
    }
}

/// Frosted-glass widget background: the system material, pinned dark, under
/// a black tint so Classic text colors stay readable in light and dark mode.
/// Offscreen renders (ImageRenderer) draw no blur; see Preview/render.swift.
struct GlassBackground: View {
    var body: some View {
        ZStack {
            Rectangle().fill(.ultraThinMaterial)
            Theme.glassTint
        }
        .environment(\.colorScheme, .dark)
    }
}
