import CoreFoundation
import Darwin
import Foundation

// FireSkySyncHelper — headless background data-sync agent.
//
// Installed as a classic launchd LaunchAgent (com.firesky.datasync). Each tick
// it invokes the bundled Rust engine's one-shot `desktop-call data_sync_tick`,
// which judges due (publication-aware) and runs only the due sources under the
// cross-process sync lock. The helper itself holds no sync logic: the engine is
// the single cross-platform authority. It records a status file the app reads
// for "last background run" visibility and posts a user notification when a
// round actually downloaded data or failed.

let helperVersion = "firesky-sync-helper-v1"

private var helperIsEnglish: Bool {
    let raw = UserDefaults(suiteName: "app.firesky.native")?.string(forKey: "appLanguage")
        ?? UserDefaults.standard.string(forKey: "appLanguage")
        ?? "system"
    if raw == "en" { return true }
    if raw == "zh" { return false }
    let preferred = Locale.preferredLanguages.first ?? "zh"
    return !preferred.hasPrefix("zh")
}

private func helperText(_ zh: String, _ en: String) -> String {
    helperIsEnglish ? en : zh
}

private func helperStrictBool(_ value: Any?) -> Bool? {
    guard let number = value as? NSNumber,
          CFGetTypeID(number) == CFBooleanGetTypeID() else { return nil }
    return number.boolValue
}

private func helperNonNegativeInt(_ value: Any?) -> Int? {
    guard let number = value as? NSNumber,
          CFGetTypeID(number) != CFBooleanGetTypeID() else { return nil }
    let raw = number.doubleValue
    guard raw.isFinite, raw >= 0, raw <= Double(Int.max / 2) else { return nil }
    let rounded = raw.rounded()
    guard abs(raw - rounded) < 1e-6 else { return nil }
    return Int(rounded)
}

private func isSymlink(_ path: String) -> Bool {
    var st = stat()
    guard lstat(path, &st) == 0 else { return false }
    return (st.st_mode & S_IFMT) == S_IFLNK
}

private func ensureNonSymlinkDirectory(_ dir: URL) -> Bool {
    let fm = FileManager.default
    if isSymlink(dir.path) { return false }
    try? fm.createDirectory(at: dir, withIntermediateDirectories: true)
    var st = stat()
    guard lstat(dir.path, &st) == 0 else { return false }
    return (st.st_mode & S_IFMT) == S_IFDIR
}

func resolveStateDirectory(_ workspace: String) -> URL {
    let fm = FileManager.default
    let root = URL(fileURLWithPath: workspace, isDirectory: true)
    if fm.fileExists(atPath: root.appendingPathComponent("data-layout-v1.json").path) {
        return root.appendingPathComponent("state", isDirectory: true)
    }
    if fm.fileExists(atPath: root.appendingPathComponent(".cache").path)
        || fm.fileExists(atPath: root.appendingPathComponent(".firesky").path) {
        return root.appendingPathComponent(".firesky/state", isDirectory: true)
    }
    return root.appendingPathComponent("state", isDirectory: true)
}

private let maxHelperLogBytes: UInt64 = 2 * 1024 * 1024
private let sharedISOFormatter = ISO8601DateFormatter()

func rotateLogIfOversized(_ path: URL, backupName: String) {
    var st = stat()
    guard lstat(path.path, &st) == 0,
          (st.st_mode & S_IFMT) == S_IFREG,
          st.st_size >= 0,
          UInt64(st.st_size) >= maxHelperLogBytes else { return }
    let rotated = path.deletingLastPathComponent().appendingPathComponent(backupName)
    if isSymlink(rotated.path) { return }
    let fm = FileManager.default
    try? fm.removeItem(at: rotated)
    try? fm.moveItem(at: path, to: rotated)
}

func logLine(_ workspace: String, _ message: String) {
    let stamp = sharedISOFormatter.string(from: Date())
    let line = "[\(stamp)] \(message)\n"
    let lineBytes = Data(line.utf8)
    let dir = resolveStateDirectory(workspace)
    if ensureNonSymlinkDirectory(dir) {
        rotateLogIfOversized(dir.appendingPathComponent("helper-launchd.log"), backupName: "helper-launchd.log.1")
        let path = dir.appendingPathComponent("helper.log")
        rotateLogIfOversized(path, backupName: "helper.log.1")
        if !isSymlink(path.path) {
            let fd = open(path.path, O_WRONLY | O_CREAT | O_APPEND | O_NOFOLLOW | O_NONBLOCK, 0o600)
            if fd >= 0 {
                var st = stat()
                if fstat(fd, &st) == 0, (st.st_mode & S_IFMT) == S_IFREG {
                    lineBytes.withUnsafeBytes { raw in
                        if let base = raw.baseAddress, !raw.isEmpty {
                            _ = write(fd, base, raw.count)
                        }
                    }
                }
                close(fd)
            }
        }
    }
    FileHandle.standardError.write(lineBytes)
}

func writeStatus(_ workspace: String, _ status: [String: Any]) {
    let dir = resolveStateDirectory(workspace)
    guard ensureNonSymlinkDirectory(dir) else { return }
    let path = dir.appendingPathComponent("helper-status.json")
    guard !isSymlink(path.path),
          let data = try? JSONSerialization.data(withJSONObject: status, options: [.prettyPrinted, .sortedKeys]) else {
        return
    }
    let temp = dir.appendingPathComponent(".helper-status-\(UUID().uuidString).tmp")
    let fd = open(temp.path, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW, 0o600)
    guard fd >= 0 else { return }
    let wroteOK: Bool = data.withUnsafeBytes { raw in
        guard let base = raw.baseAddress else { return raw.isEmpty }
        var remaining = raw.count
        var offset = 0
        while remaining > 0 {
            let written = write(fd, base.advanced(by: offset), remaining)
            if written <= 0 { return false }
            offset += written
            remaining -= written
        }
        return fsync(fd) == 0
    }
    close(fd)
    guard wroteOK, !isSymlink(path.path) else {
        unlink(temp.path)
        return
    }
    if rename(temp.path, path.path) != 0 {
        unlink(temp.path)
    }
}

func notify(_ title: String, _ body: String, workspace: String, stamp: String, outcome: String) {
    // Route sync notifications via DistributedNotificationCenter so FireSky.app posts
    // a native UNUserNotificationCenter banner instead of external AppleScript attribution.
    DistributedNotificationCenter.default().postNotificationName(
        Notification.Name("com.firesky.sync.completed"),
        object: nil,
        userInfo: [
            "id": stamp,
            "title": title,
            "body": body,
            "outcome": outcome,
            "workspace": workspace,
        ],
        deliverImmediately: true
    )
}

// Resolve the bundle Resources directory. The helper lives at
// FireSky.app/Contents/MacOS/FireSkySyncHelper, so Bundle.main resolves to the
// enclosing .app; fall back to the executable's sibling Resources for dev runs.
func resourcesDirectory() -> URL? {
    if let resources = Bundle.main.resourceURL,
       FileManager.default.fileExists(atPath: resources.appendingPathComponent("firesky-engine").path) {
        return resources
    }
    let executable = URL(fileURLWithPath: CommandLine.arguments[0]).resolvingSymlinksInPath()
    let contents = executable.deletingLastPathComponent().deletingLastPathComponent()
    let sibling = contents.appendingPathComponent("Resources", isDirectory: true)
    if FileManager.default.fileExists(atPath: sibling.appendingPathComponent("firesky-engine").path) {
        return sibling
    }
    return Bundle.main.resourceURL
}

func resolveEngine(_ workspace: String, _ resources: URL?) -> String? {
    let env = ProcessInfo.processInfo.environment
    if let raw = env["FIRESKY_RUST_ENGINE_BIN"]?.trimmingCharacters(in: .whitespacesAndNewlines),
       !raw.isEmpty,
       FileManager.default.isExecutableFile(atPath: raw) {
        return raw
    }
    if let resources {
        let bundled = resources.appendingPathComponent("firesky-engine").path
        if FileManager.default.isExecutableFile(atPath: bundled) { return bundled }
    }
    let dev = URL(fileURLWithPath: workspace).appendingPathComponent("engine/target/release/firesky-engine").path
    if FileManager.default.isExecutableFile(atPath: dev) { return dev }
    return nil
}

func engineEnvironment(_ workspace: String, _ resources: URL?) -> [String: String] {
    var env = ProcessInfo.processInfo.environment
    env["FIRESKY_WORKSPACE"] = workspace
    let explicitDecoder = env["FIRESKY_ECCODES_LIBRARY"]?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
    if explicitDecoder.isEmpty {
        env.removeValue(forKey: "FIRESKY_ECCODES_LIBRARY")
    } else {
        env["FIRESKY_ECCODES_LIBRARY"] = explicitDecoder
    }
    guard let resources else { return env }
    let appData = resources.appendingPathComponent("app-data", isDirectory: true)
    if FileManager.default.fileExists(atPath: appData.path) {
        env["FIRESKY_RESOURCE_DIR"] = appData.path
        env["FIRESKY_REQUIRE_APP_RESOURCES"] = "1"
    }
    let decoder = resources.appendingPathComponent("lib/libeccodes.dylib").path
    if explicitDecoder.isEmpty, FileManager.default.fileExists(atPath: decoder) {
        env["FIRESKY_ECCODES_LIBRARY"] = decoder
        env["ECCODES_DEFINITION_PATH"] = resources.appendingPathComponent("eccodes/definitions").path
        env["ECCODES_SAMPLES_PATH"] = resources.appendingPathComponent("eccodes/samples").path
    }
    return env
}

let sourceLabels: [(key: String, label: String)] = [("cams", "CAMS"), ("gfs", "GFS"), ("ec", "EC")]

func statusText(_ status: String) -> String {
    switch status {
    case "synced": return helperText("已同步", "Synced")
    case "current": return helperText("已是最新", "Up to date")
    case "failed": return helperText("失败", "Failed")
    case "cancelled": return helperText("已取消", "Cancelled")
    case "in_progress": return helperText("后台同步中", "Syncing in background")
    default: return status.isEmpty ? helperText("无结果", "No result") : status
    }
}

// Build a human summary + per-source rows from a tick `round` object.
func summarizeRound(_ round: [String: Any]) -> (summary: String, sources: [String: Any], downloaded: Bool, failed: Bool, cancelled: Bool, inProgress: Bool) {
    let sources = round["sources"] as? [String: Any] ?? [:]
    var parts: [String] = []
    var rows: [String: Any] = [:]
    var downloaded = false
    var failed = false
    var cancelled = false
    var inProgress = false
    for source in sourceLabels {
        guard let row = sources[source.key] as? [String: Any] else { continue }
        let status = row["status"] as? String ?? ""
        let files = helperNonNegativeInt(row["downloaded"])
            ?? (row["files"] as? [Any])?.count
            ?? helperNonNegativeInt(row["files"])
            ?? 0
        let displayLabel = (source.key == "cams" && (row["aerosol_source"] as? String) == "geos-fp")
            ? "GEOS-FP"
            : source.label
        var detail = "\(displayLabel) \(statusText(status))"
        if status == "synced", files > 0 {
            detail += helperText(" \(files) 文件", " (\(files) files)")
        }
        let firstError = (row["error"] as? String).flatMap { $0.isEmpty ? nil : $0 }
            ?? (row["errors"] as? [String])?.first(where: { !$0.isEmpty })
        if status == "failed", let firstError {
            detail += helperText("（\(firstError)）", " (\(firstError))")
        }
        parts.append(detail)
        rows[source.key] = ["status": status, "files": files]
        if status == "synced" { downloaded = true }
        if status == "failed" { failed = true }
        if status == "cancelled" { cancelled = true }
        if status == "in_progress" { inProgress = true }
    }
    let separator = helperText("、", ", ")
    let summary = parts.isEmpty
        ? helperText("没有可同步的数据源", "No enabled sources to sync")
        : parts.joined(separator: separator)
    return (summary, rows, downloaded, failed, cancelled, inProgress)
}

func run() -> Int32 {
    let arguments = Array(CommandLine.arguments.dropFirst())
    guard arguments.contains("--sync-helper") else {
        FileHandle.standardError.write(Data("usage: FireSkySyncHelper --sync-helper [--workspace PATH]\n".utf8))
        return 2
    }
    let env = ProcessInfo.processInfo.environment
    var workspace = env["FIRESKY_WORKSPACE"] ?? ""
    if let index = arguments.firstIndex(of: "--workspace") {
        guard index + 1 < arguments.count, !arguments[index + 1].hasPrefix("--") else {
            FileHandle.standardError.write(Data("FireSkySyncHelper: --workspace requires a path argument\n".utf8))
            return 2
        }
        workspace = arguments[index + 1]
    }
    workspace = workspace.trimmingCharacters(in: .whitespacesAndNewlines)
    guard !workspace.isEmpty else {
        FileHandle.standardError.write(Data("FireSkySyncHelper: FIRESKY_WORKSPACE is not set\n".utf8))
        return 2
    }
    var isDirectory: ObjCBool = false
    guard FileManager.default.fileExists(atPath: workspace, isDirectory: &isDirectory), isDirectory.boolValue else {
        FileHandle.standardError.write(Data("FireSkySyncHelper: workspace does not exist: \(workspace)\n".utf8))
        return 2
    }
    let resources = resourcesDirectory()
    guard let engine = resolveEngine(workspace, resources) else {
        logLine(workspace, "engine binary not found")
        writeStatus(workspace, [
            "contract": helperVersion, "last_run_utc": sharedISOFormatter.string(from: Date()),
            "outcome": "failed",
            "summary": helperText("未找到 Rust 引擎", "Rust engine binary not found"),
            "error": "engine binary not found",
        ])
        return 1
    }

    let process = Process()
    process.executableURL = URL(fileURLWithPath: engine)
    process.arguments = ["desktop-call", "--workspace", workspace, "data_sync_tick"]
    process.currentDirectoryURL = URL(fileURLWithPath: workspace)
    process.environment = engineEnvironment(workspace, resources)
    let stdout = Pipe(), stderr = Pipe()
    process.standardOutput = stdout
    process.standardError = stderr
    do {
        try process.run()
    } catch {
        logLine(workspace, "failed to launch engine: \(error.localizedDescription)")
        return 1
    }
    var errData = Data()
    let readGroup = DispatchGroup()
    readGroup.enter()
    DispatchQueue.global(qos: .utility).async {
        errData = stderr.fileHandleForReading.readDataToEndOfFile()
        readGroup.leave()
    }
    let outData = stdout.fileHandleForReading.readDataToEndOfFile()
    readGroup.wait()
    process.waitUntilExit()
    let errText = String(data: errData, encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
    let stamp = sharedISOFormatter.string(from: Date())
    let notifyTitle = helperText("FireSky 数据同步", "FireSky Data Sync")

    if process.terminationStatus != 0 {
        // A concurrent round (app or another helper) holds the cross-process
        // lock: this is a normal yield, not a failure. Match exact lock phrases
        // so genuine failures like "inactive" or "interactive" are not swallowed.
        let lowerErr = errText.lowercased()
        if lowerErr.contains("is active")
            || lowerErr.contains("already active")
            || lowerErr.contains("lock timeout")
            || lowerErr.contains("lock timed out") {
            logLine(workspace, "skipped: another sync/operation is active")
            writeStatus(workspace, [
                "contract": helperVersion, "last_run_utc": stamp,
                "outcome": "busy",
                "summary": helperText("另一轮同步正在进行，本次让路", "Another sync or forecast is active; skipped this tick"),
                "error": "",
            ])
            return 0
        }
        logLine(workspace, "engine failed: \(errText)")
        writeStatus(workspace, [
            "contract": helperVersion, "last_run_utc": stamp,
            "outcome": "failed",
            "summary": helperText("同步失败", "Sync failed"),
            "error": errText,
        ])
        notify(
            notifyTitle,
            helperText("后台同步失败：\(errText)", "Background sync failed: \(errText)"),
            workspace: workspace,
            stamp: stamp,
            outcome: "failed"
        )
        return 1
    }

    guard let result = try? JSONSerialization.jsonObject(with: outData) as? [String: Any] else {
        logLine(workspace, "engine returned unparseable output")
        writeStatus(workspace, [
            "contract": helperVersion, "last_run_utc": stamp,
            "outcome": "failed",
            "summary": helperText("引擎输出无法解析", "Unparseable engine output"),
            "error": "unparseable output",
        ])
        return 1
    }
    if helperStrictBool(result["skipped"]) == true {
        logLine(workspace, "skipped: no sources due")
        writeStatus(workspace, [
            "contract": helperVersion, "last_run_utc": stamp,
            "outcome": "skipped",
            "summary": helperText("暂无到期的数据源", "No sources due for sync"),
            "error": "",
        ])
        return 0
    }
    let round = result["round"] as? [String: Any] ?? [:]
    let summary = summarizeRound(round)
    let outcome: String
    if summary.failed {
        outcome = "failed"
    } else if summary.downloaded {
        outcome = "synced"
    } else if summary.cancelled {
        outcome = "cancelled"
    } else if summary.inProgress {
        outcome = "busy"
    } else {
        outcome = "current"
    }
    logLine(workspace, "round complete: \(summary.summary)")
    writeStatus(workspace, [
        "contract": helperVersion, "last_run_utc": stamp,
        "outcome": outcome,
        "summary": summary.summary, "sources": summary.sources, "error": "",
    ])
    if summary.downloaded || summary.failed {
        notify(notifyTitle, summary.summary, workspace: workspace, stamp: stamp, outcome: summary.failed ? "failed" : "synced")
    }
    return 0
}

exit(run())
