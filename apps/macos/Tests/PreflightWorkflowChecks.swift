import Foundation

@main
enum PreflightWorkflowChecks {
    @MainActor
    static func main() async throws {
        if CommandLine.arguments.dropFirst().first == "desktop" {
            runEngineFixture()
            return
        }
        let workspace = FileManager.default.temporaryDirectory
            .appendingPathComponent("firesky-preflight-workflow-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: workspace, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: workspace) }
        setenv("FIRESKY_NATIVE_BACKEND", "jsonl", 1)
        setenv("FIRESKY_NATIVE_SNAPSHOT", "preflight-workflow", 1)
        setenv("FIRESKY_WORKSPACE", workspace.path, 1)
        let store = Store()
        store.sessionPersistenceEnabled = false
        try store.engine.start(workspace: workspace.path, engineBinary: CommandLine.arguments[0])
        defer { store.engine.stop() }
        store.showPreflight = true
        store.error = "Previous check failed"
        store.lastRawError = store.error
        store.refreshCheck()
        precondition(store.error.isEmpty && store.lastRawError.isEmpty)
        try await wait { store.session != nil && !store.busy }
        precondition(store.publicationsPending)

        store.autoForecastAfterPrepare = true
        store.prepare()
        precondition(!store.publicationsPending)
        try await wait { !store.busy && store.showCycleAgeConfirm }
        precondition(store.ready && store.needsCycleAgeConfirmation)
        precondition(store.showPreflight && store.result == nil)
        // The mock ignores cancellation and delivers the old report late.
        try await Task.sleep(for: .milliseconds(700))
        precondition(store.ready && store.rows.allSatisfy(\.ready))
        precondition(!store.publicationsPending)

        store.showCycleAgeConfirm = false
        store.autoForecastAfterPrepare = false
        store.prepare()
        try await wait { !store.busy }
        precondition(store.ready && !store.showCycleAgeConfirm)
        print("macOS preflight workflow: retry, late publication, automatic confirmation, manual start passed")
    }

    @MainActor
    private static func wait(_ predicate: () -> Bool) async throws {
        let deadline = Date().addingTimeInterval(10)
        while !predicate() && Date() < deadline {
            try await Task.sleep(for: .milliseconds(10))
        }
        precondition(predicate(), "Preflight workflow timed out")
    }

    private static func runEngineFixture() {
        let outputLock = NSLock()
        func reply(_ id: String, _ result: [String: Any]) {
            let data = try! JSONSerialization.data(withJSONObject: ["id": id, "type": "result", "result": result])
            outputLock.lock()
            FileHandle.standardOutput.write(data + Data([10]))
            outputLock.unlock()
        }
        func report(ready: Bool) -> [String: Any] {
            ["ready": ready, "datasets": [[
                "source": "cams", "aerosol_source": "geos-fp", "ready": ready,
                "verified": false, "is_latest": false, "missing_count": ready ? 0 : 1,
                "request_cycle": "2026-12-04 00Z",
            ]]]
        }
        while let line = readLine(), let data = line.data(using: .utf8),
              let request = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let id = request["id"] as? String {
            switch request["method"] as? String {
            case "check":
                reply(id, ["session": "preflight-fixture", "report": report(ready: false)])
            case "publications":
                let stale = report(ready: false)
                DispatchQueue.global().asyncAfter(deadline: .now() + .milliseconds(500)) {
                    reply(id, ["session": "preflight-fixture", "report": stale])
                }
            case "prepare":
                reply(id, ["session": "preflight-fixture", "report": report(ready: true)])
            case "dismiss", "cancel":
                reply(id, [:])
            default:
                preconditionFailure("Unexpected mock engine request: \(request)")
            }
        }
    }
}
