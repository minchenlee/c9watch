import Foundation

/// Status bucket written by `src-tauri/src/macos_widget.rs` (`statusKind`).
enum StatusKind: String, Codable {
    case working, permission, input, connecting, none
}

/// The JSON file the app writes on each session change.
/// Contract fixture: `macos-widget/Fixtures/widget.json`.
struct C9WatchSnapshot: Codable, Equatable {
    var hasSession: Bool
    var provider: String
    var title: String
    var status: String
    var statusKind: StatusKind
    var project: String
    var latestMessage: String
    var workingCount: Int
    var approvalCount: Int
    var waitingCount: Int

    enum CodingKeys: String, CodingKey {
        case hasSession, provider, title, status, statusKind, project, latestMessage
        case workingCount, approvalCount, waitingCount
    }

    init(
        hasSession: Bool,
        provider: String,
        title: String,
        status: String,
        statusKind: StatusKind,
        project: String,
        latestMessage: String,
        workingCount: Int = 0,
        approvalCount: Int = 0,
        waitingCount: Int = 0
    ) {
        self.hasSession = hasSession
        self.provider = provider
        self.title = title
        self.status = status
        self.statusKind = statusKind
        self.project = project
        self.latestMessage = latestMessage
        self.workingCount = workingCount
        self.approvalCount = approvalCount
        self.waitingCount = waitingCount
    }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        hasSession = try container.decode(Bool.self, forKey: .hasSession)
        provider = try container.decode(String.self, forKey: .provider)
        title = try container.decode(String.self, forKey: .title)
        status = try container.decode(String.self, forKey: .status)
        // Version 1 files (before statusKind) and unknown values fall back.
        let kind = try container.decodeIfPresent(String.self, forKey: .statusKind)
        statusKind = kind.flatMap(StatusKind.init(rawValue:)) ?? (hasSession ? .working : .none)
        project = try container.decode(String.self, forKey: .project)
        latestMessage = try container.decode(String.self, forKey: .latestMessage)
        workingCount = try container.decodeIfPresent(Int.self, forKey: .workingCount) ?? 0
        approvalCount = try container.decodeIfPresent(Int.self, forKey: .approvalCount) ?? 0
        waitingCount = try container.decodeIfPresent(Int.self, forKey: .waitingCount) ?? 0
    }

    var totalCount: Int { workingCount + approvalCount + waitingCount }

    /// Same text as the app writes when there are no sessions.
    static let empty = C9WatchSnapshot(
        hasSession: false,
        provider: "C9WATCH",
        title: "No active sessions",
        status: "Idle",
        statusKind: .none,
        project: "",
        latestMessage: "Start a Claude Code or Codex session."
    )

    static let placeholder = C9WatchSnapshot(
        hasSession: true,
        provider: "CLAUDE CODE",
        title: "Refactor session polling",
        status: "Working",
        statusKind: .working,
        project: "c9watch",
        latestMessage: "Running the test suite.",
        workingCount: 2,
        approvalCount: 1,
        waitingCount: 1
    )
}
