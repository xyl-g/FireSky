import Foundation
import Combine
import Darwin

private let engineBundleEnvironmentLock = NSLock()
private nonisolated(unsafe) var engineBundleEnvironmentConfigured = false

struct EngineError: LocalizedError {
    let message: String
    var errorDescription: String? { message }
}

@MainActor
final class EngineClient: ObservableObject {
    @Published var connected = false
    private var ffi: FFIEngine?
    private var process: Process?
    private var input: FileHandle?
    private var stdoutSource: DispatchSourceRead?
    private var pending: [String: CheckedContinuation<JSONObject, Error>] = [:]
    private var progress: [String: (JSONObject) -> Void] = [:]
    private var nativeLocation: EngineClient?
    private let ffiStopGroup = DispatchGroup()
    private(set) var workspace: String = ""

    func start(workspace: String, engineBinary: String = "") throws {
        stopAndWait()
        let trimmedWorkspace = workspace.trimmingCharacters(in: .whitespacesAndNewlines)
        let root = URL(fileURLWithPath: trimmedWorkspace)
        var isDirectory: ObjCBool = false
        guard !trimmedWorkspace.isEmpty,
              FileManager.default.fileExists(atPath: root.path, isDirectory: &isDirectory),
              isDirectory.boolValue else {
            throw EngineError(message: L10n.text("请选择有效的 FireSky 数据目录。", "Please select a valid FireSky data directory."))
        }
        let environment = ProcessInfo.processInfo.environment
        // Production and source-tree runs both use the FFI by default. The
        // JSONL process is a deliberate developer diagnostic path only.
        let rawBackend = environment["FIRESKY_NATIVE_BACKEND"]?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let backend = rawBackend.isEmpty ? "ffi" : rawBackend
        // Dev/test runs pass an explicit engine binary; the dylib ships in the
        // same build directory right next to it.
        let trimmedEngineBin = engineBinary.trimmingCharacters(in: .whitespacesAndNewlines)
        var engineBins = [trimmedEngineBin]
        if let envBin = environment["FIRESKY_RUST_ENGINE_BIN"]?.trimmingCharacters(in: .whitespacesAndNewlines),
           !envBin.isEmpty {
            engineBins.append(envBin)
        }
        let engineBinarySiblings = engineBins
            .filter { !$0.isEmpty }
            .map { URL(fileURLWithPath: $0).deletingLastPathComponent()
                .appendingPathComponent("libfiresky_engine.dylib").path }
        let explicitFFILib = environment["FIRESKY_ENGINE_FFI_LIBRARY"]?.trimmingCharacters(in: .whitespacesAndNewlines)
        var ffiCandidatePaths: [String?] = [explicitFFILib?.isEmpty == false ? explicitFFILib : nil]
        for sibling in engineBinarySiblings {
            ffiCandidatePaths.append(sibling)
        }
        // The native release script places the dylib in the standard
        // `.app/Contents/Frameworks` directory. `privateFrameworksPath`
        // points to `PrivateFrameworks`, so it does not cover this path.
        ffiCandidatePaths.append(Bundle.main.bundleURL
            .appendingPathComponent("Contents/Frameworks/libfiresky_engine.dylib")
            .path)
        if let sharedFrameworks = Bundle.main.sharedFrameworksPath {
            ffiCandidatePaths.append(URL(fileURLWithPath: sharedFrameworks)
                .appendingPathComponent("libfiresky_engine.dylib").path)
        }
        if let privateFrameworks = Bundle.main.privateFrameworksPath {
            ffiCandidatePaths.append(URL(fileURLWithPath: privateFrameworks)
                .appendingPathComponent("libfiresky_engine.dylib").path)
        }
        if let resources = Bundle.main.resourceURL {
            ffiCandidatePaths.append(resources
                .appendingPathComponent("libfiresky_engine.dylib").path)
        }
        ffiCandidatePaths.append(root
            .appendingPathComponent("engine/target/release/libfiresky_engine.dylib").path)
        let ffiCandidates = ffiCandidatePaths.compactMap { $0 }.filter { !$0.isEmpty }
        let isBundledApp = Bundle.main.bundleURL.pathExtension == "app"
        guard backend == "ffi" || backend == "jsonl" else {
            throw EngineError(message: L10n.text("未知的 FireSky 后端：\(backend)。", "Unknown FireSky backend: \(backend)."))
        }
        if isBundledApp && backend == "jsonl" {
            throw EngineError(message: L10n.text("正式 FireSky 应用不允许使用 JSONL 后端。", "JSONL backend is not allowed in the bundled FireSky app."))
        }
        if isBundledApp {
            guard let resources = Bundle.main.resourceURL else {
                throw EngineError(message: L10n.text("FireSky 应用资源目录不可用，请重新安装。", "FireSky app resources directory is unavailable; please reinstall."))
            }
            let appData = resources.appendingPathComponent("app-data", isDirectory: true)
            let manifest = appData.appendingPathComponent("RESOURCE-MANIFEST.json")
            guard FileManager.default.fileExists(atPath: appData.path),
                  FileManager.default.fileExists(atPath: manifest.path) else {
                throw EngineError(message: L10n.text("FireSky 安装包缺少应用资源，请重新安装。", "FireSky bundle is missing required app resources; please reinstall."))
            }
        }
        if backend == "ffi",
           let ffiPath = ffiCandidates.first(where: { FileManager.default.fileExists(atPath: $0) }) {
            do {
                try Self.configureBundleEnvironmentIfNeeded()
                ffi = try FFIEngine(libraryPath: ffiPath, workspace: trimmedWorkspace)
                try spawnNativeLocation(workspace: trimmedWorkspace,
                                        environment: ProcessInfo.processInfo.environment)
                self.workspace = trimmedWorkspace
                return
            } catch {
                stop()
                if backend == "ffi" || isBundledApp {
                    throw error
                }
            }
        } else if backend == "ffi" {
            throw EngineError(message: L10n.text("未找到 Rust FFI 动态库，请重新安装 FireSky。", "Rust FFI dynamic library not found; please reinstall FireSky."))
        }
        var env = ProcessInfo.processInfo.environment
        if let resources = Bundle.main.resourceURL {
            let decoder = resources.appendingPathComponent("lib/libeccodes.dylib").path
            let existingEccodes = env["FIRESKY_ECCODES_LIBRARY"]?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            if existingEccodes.isEmpty,
               FileManager.default.fileExists(atPath: decoder) {
                env["FIRESKY_ECCODES_LIBRARY"] = decoder
                env["ECCODES_DEFINITION_PATH"] = resources.appendingPathComponent("eccodes/definitions").path
                env["ECCODES_SAMPLES_PATH"] = resources.appendingPathComponent("eccodes/samples").path
            }
        }
        let explicitEnvBin = env["FIRESKY_RUST_ENGINE_BIN"]?.trimmingCharacters(in: .whitespacesAndNewlines)
        let explicit = (explicitEnvBin?.isEmpty == false ? explicitEnvBin : nil)
            ?? (trimmedEngineBin.isEmpty ? nil : trimmedEngineBin)
        if let explicit, !FileManager.default.isExecutableFile(atPath: explicit) {
            throw EngineError(message: L10n.text("指定的 Rust 引擎不可执行，请检查引擎路径。", "Specified Rust engine binary is not executable; check the engine path."))
        }
        let candidates = [
            explicit,
            Bundle.main.resourceURL?.appendingPathComponent("firesky-engine").path,
            root.appendingPathComponent("engine/target/release/firesky-engine").path
        ].compactMap { $0 }.filter { !$0.isEmpty }
        guard let binary = candidates.first(where: { FileManager.default.isExecutableFile(atPath: $0) }) else {
            throw EngineError(message: L10n.text("Rust 引擎不可用，请选择 firesky-engine 或重新安装 FireSky。", "Rust engine unavailable; select firesky-engine or reinstall FireSky."))
        }
        do {
            try launch(workspace: trimmedWorkspace, executable: binary,
                       arguments: ["desktop", "--workspace", root.path], environment: env)
            try spawnNativeLocation(workspace: trimmedWorkspace, environment: env)
        } catch {
            stop()
            throw error
        }
    }

    /// Optional development sidecar (`FIRESKY_LOCATION_ENGINE_BIN`): a separate
    /// Rust child that serves `search`/`metadata`/`inventory`. It must pass the
    /// handshake validation before any call is routed to it.
    private func spawnNativeLocation(workspace: String, environment env: [String: String]) throws {
        let binary = env["FIRESKY_LOCATION_ENGINE_BIN"]?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        guard !binary.isEmpty else { return }
        guard FileManager.default.isExecutableFile(atPath: binary) else {
            throw EngineError(message: L10n.text("Rust 位置引擎不可执行，请检查 FIRESKY_LOCATION_ENGINE_BIN。",
                                                 "Rust location engine is not executable; check FIRESKY_LOCATION_ENGINE_BIN."))
        }
        let location = EngineClient()
        var arguments = ["desktop-location"]
        if let config = env["FIRESKY_LOCATION_CONFIG"]?.trimmingCharacters(in: .whitespacesAndNewlines), !config.isEmpty {
            arguments += ["--config", config]
        }
        try location.launch(workspace: workspace, executable: binary,
                            arguments: arguments, environment: env,
                            logName: "location-engine.log")
        nativeLocation = location
    }

    /// Sets bundle-relative resource paths once at startup before background
    /// worker threads are active; calling `setenv` repeatedly at runtime races
    /// with concurrent `getenv` reads in native libraries.
    nonisolated static func configureBundleEnvironmentIfNeeded() throws {
        engineBundleEnvironmentLock.lock()
        defer { engineBundleEnvironmentLock.unlock() }
        if engineBundleEnvironmentConfigured { return }
        guard let resources = Bundle.main.resourceURL else {
            if Bundle.main.bundleURL.pathExtension == "app" {
                throw EngineError(message: L10n.text("FireSky 应用资源目录不可用，请重新安装。", "FireSky app resources directory is unavailable; please reinstall."))
            }
            engineBundleEnvironmentConfigured = true
            return
        }
        let appData = resources.appendingPathComponent("app-data").path
        if FileManager.default.fileExists(atPath: appData) {
            setenv("FIRESKY_RESOURCE_DIR", appData, 1)
            setenv("FIRESKY_REQUIRE_APP_RESOURCES", "1", 1)
        } else if Bundle.main.bundleURL.pathExtension == "app" {
            throw EngineError(message: L10n.text("FireSky 安装包缺少应用资源，请重新安装。", "FireSky bundle is missing required app resources; please reinstall."))
        }
        let decoder = resources.appendingPathComponent("lib/libeccodes.dylib").path
        if FileManager.default.fileExists(atPath: decoder) {
            setenv("FIRESKY_ECCODES_LIBRARY", decoder, 1)
            setenv("ECCODES_DEFINITION_PATH", resources.appendingPathComponent("eccodes/definitions").path, 1)
            setenv("ECCODES_SAMPLES_PATH", resources.appendingPathComponent("eccodes/samples").path, 1)
        }
        engineBundleEnvironmentConfigured = true
    }

    private func launch(workspace: String, executable: String, arguments: [String],
                        environment env: [String: String], logName: String = "engine.log") throws {
        let root = URL(fileURLWithPath: workspace)
        let child = Process()
        let stdin = Pipe(), stdout = Pipe()
        child.executableURL = URL(fileURLWithPath: executable)
        child.arguments = arguments
        child.currentDirectoryURL = root
        child.environment = env
        child.standardInput = stdin
        child.standardOutput = stdout
        let fileManager = FileManager.default
        let customLogDir = env["FIRESKY_NATIVE_LOG_DIR"]?.trimmingCharacters(in: .whitespacesAndNewlines)
        let logRoot = (customLogDir?.isEmpty == false ? customLogDir : nil).map { URL(fileURLWithPath: $0) }
            ?? fileManager.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("FireSky", isDirectory: true)
        try fileManager.createDirectory(at: logRoot, withIntermediateDirectories: true)
        let logPath = logRoot.appendingPathComponent(logName)
        var useLogFile = (try? fileManager.attributesOfItem(atPath: logRoot.path)[.type] as? FileAttributeType) == .typeDirectory
        if useLogFile, let attrs = try? fileManager.attributesOfItem(atPath: logPath.path) {
            if attrs[.type] as? FileAttributeType != .typeRegular {
                useLogFile = false
            } else if let size = attrs[.size] as? UInt64, size >= 4 * 1024 * 1024 {
                let rotated = logRoot.appendingPathComponent("\(logName).1")
                try? fileManager.removeItem(at: rotated)
                try? fileManager.moveItem(at: logPath, to: rotated)
            }
        }
        let log: FileHandle
        if useLogFile {
            if !fileManager.fileExists(atPath: logPath.path) {
                fileManager.createFile(atPath: logPath.path, contents: nil)
            }
            if let opened = try? FileHandle(forWritingTo: logPath) {
                _ = try? opened.seekToEnd()
                log = opened
            } else {
                log = FileHandle.nullDevice
            }
        } else {
            log = FileHandle.nullDevice
        }
        child.standardError = log
        let output = stdout.fileHandleForReading
        child.terminationHandler = { [weak self] _ in
            // Fallback only if a grandchild holds stdout open after child exit;
            // normally the stdout reader drains final JSONL responses on EOF first.
            Task { @MainActor in
                try? await Task.sleep(nanoseconds: 200_000_000)
                guard let self, self.process === child else { return }
                let oldSource = self.stdoutSource
                self.stdoutSource = nil
                oldSource?.cancel()
                self.process = nil
                try? self.input?.close()
                self.input = nil
                self.failAll(L10n.text("引擎已退出，请在设置中重新连接。", "Engine exited; please reconnect in Settings."))
            }
        }
        do {
            try child.run()
        } catch {
            if log !== FileHandle.nullDevice { try? log.close() }
            throw error
        }
        if log !== FileHandle.nullDevice { try? log.close() }
        let fd = output.fileDescriptor
        let flags = fcntl(fd, F_GETFL)
        if flags >= 0 {
            _ = fcntl(fd, F_SETFL, flags | O_NONBLOCK)
        }
        let readQueue = DispatchQueue(label: "com.firesky.engine.stdout", qos: .userInitiated)
        let source = DispatchSource.makeReadSource(fileDescriptor: fd, queue: readQueue)
        var buffer = Data()
        var readOffset = buffer.startIndex
        var scratch = [UInt8](repeating: 0, count: 65536)
        source.setCancelHandler {
            try? output.close()
        }
        source.setEventHandler { [weak self, weak source] in
            var lines: [Data] = []
            var reachedEOF = false
            while true {
                let count = scratch.withUnsafeMutableBytes { ptr -> Int in
                    guard let base = ptr.baseAddress else { return -1 }
                    return Darwin.read(fd, base, ptr.count)
                }
                if count > 0 {
                    buffer.append(contentsOf: scratch[0..<count])
                    while let newline = buffer[readOffset...].firstIndex(of: 10) {
                        lines.append(Data(buffer[readOffset..<newline]))
                        readOffset = buffer.index(after: newline)
                    }
                    if readOffset == buffer.endIndex {
                        buffer.removeAll(keepingCapacity: buffer.count <= 256 * 1024)
                        readOffset = buffer.startIndex
                    } else if buffer.distance(from: buffer.startIndex, to: readOffset) > 64 * 1024 {
                        buffer.removeSubrange(..<readOffset)
                        readOffset = buffer.startIndex
                    }
                } else if count == 0 {
                    reachedEOF = true
                    break
                } else {
                    let err = errno
                    if err == EINTR { continue }
                    if err == EAGAIN || err == EWOULDBLOCK { break }
                    reachedEOF = true
                    break
                }
            }
            if !lines.isEmpty {
                let batch = lines
                DispatchQueue.main.async {
                    MainActor.assumeIsolated {
                        guard let self, self.process === child else { return }
                        for line in batch {
                            self.receive(line)
                        }
                    }
                }
            }
            if reachedEOF {
                source?.cancel()
                DispatchQueue.main.async {
                    MainActor.assumeIsolated {
                        guard let self, self.process === child else { return }
                        self.process = nil
                        try? self.input?.close()
                        self.input = nil
                        self.stdoutSource = nil
                        self.failAll(L10n.text("引擎已退出，请在设置中重新连接。", "Engine exited; please reconnect in Settings."))
                    }
                }
            }
        }
        self.process = child
        self.input = stdin.fileHandleForWriting
        self.workspace = workspace
        self.stdoutSource = source
        source.resume()
    }

    func call(_ method: String, _ params: JSONObject = [:],
              progress onProgress: ((JSONObject) -> Void)? = nil) async throws -> JSONObject {
        try Task.checkCancellation()
        if (method == "search" || method == "metadata" || method == "inventory"), let nativeLocation {
            return try await nativeLocation.call(method, params, progress: onProgress)
        }
        if method == "hello", let nativeLocation {
            let hello = try await nativeLocation.call("hello")
            let methods = Set(hello["capabilities"] as? [String] ?? [])
            guard hello["protocol"] as? Int == 1,
                  hello["engine"] as? String == "firesky-rust-location",
                  methods.isSuperset(of: ["search", "metadata", "inventory", "cancel"]) else {
                throw EngineError(message: L10n.text("Rust 位置引擎协议不匹配。", "Rust location engine protocol mismatch."))
            }
        }
        if let ffi {
            return try await ffi.call(method, params, progress: onProgress)
        }
        guard let process, process.isRunning, let input else {
            throw EngineError(message: L10n.text("引擎未连接，请检查设置。", "Engine is not connected; check Settings."))
        }
        let id = UUID().uuidString
        let request: JSONObject = ["id": id, "method": method, "params": params]
        guard JSONSerialization.isValidJSONObject(request) else {
            throw EngineError(message: L10n.text("请求参数包含无效数值，无法发送。", "Request parameters contain invalid numeric values and cannot be sent."))
        }
        var data = try JSONSerialization.data(withJSONObject: request)
        data.append(10)
        guard data.count <= 1024 * 1024 else {
            throw EngineError(message: L10n.text("请求过大，请缩小输入内容。", "Request is too large; reduce the input size."))
        }
        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { continuation in
                pending[id] = continuation
                progress[id] = onProgress
                do { try input.write(contentsOf: data) }
                catch {
                    pending.removeValue(forKey: id)?.resume(throwing: error)
                    progress.removeValue(forKey: id)
                }
            }
        } onCancel: {
            Task { @MainActor [weak self] in
                guard let self, let input = self.input else { return }
                let cancel: JSONObject = ["id": UUID().uuidString, "method": "cancel",
                                          "params": ["request_id": id]]
                if var bytes = try? JSONSerialization.data(withJSONObject: cancel) {
                    bytes.append(10)
                    try? input.write(contentsOf: bytes)
                }
            }
        }
    }

    private func receive(_ bytes: Data) {
        guard let object = try? JSONSerialization.jsonObject(with: bytes) as? JSONObject,
              let id = object["id"] as? String,
              let type = object["type"] as? String else { return }
        switch type {
        case "progress":
            progress[id]?(object["event"] as? JSONObject ?? [:])
        case "error":
            guard let continuation = pending.removeValue(forKey: id) else { return }
            progress.removeValue(forKey: id)
            let error = object["error"] as? JSONObject ?? [:]
            continuation.resume(throwing: EngineError(
                message: error["message"] as? String ?? L10n.text("操作失败", "Operation failed")
            ))
        case "result":
            guard let continuation = pending.removeValue(forKey: id) else { return }
            progress.removeValue(forKey: id)
            continuation.resume(returning: object["result"] as? JSONObject ?? [:])
        default:
            return
        }
    }

    private func failAll(_ message: String) {
        connected = false
        let continuations = pending.values
        pending.removeAll()
        progress.removeAll()
        for continuation in continuations {
            continuation.resume(throwing: EngineError(message: message))
        }
    }

    func stop() {
        let currentFFI = ffi
        ffi = nil
        if let currentFFI {
            let stopGroup = ffiStopGroup
            stopGroup.enter()
            Task.detached(priority: .utility) {
                defer { stopGroup.leave() }
                currentFFI.stop()
            }
        }
        let location = nativeLocation
        nativeLocation = nil
        location?.stop()
        let oldSource = stdoutSource
        stdoutSource = nil
        oldSource?.cancel()
        let old = process
        process = nil
        try? input?.close()
        input = nil
        old?.terminate()
        failAll(L10n.text("引擎连接已关闭。", "Engine connection closed."))
    }

    /// 供应用退出与更新重启前同步等待在途 Rust FFI 线程与子进程优雅结束。
    func stopAndWait() {
        let currentFFI = ffi
        ffi = nil
        currentFFI?.stop()
        ffiStopGroup.wait()
        let location = nativeLocation
        nativeLocation = nil
        location?.stopAndWait()
        let oldSource = stdoutSource
        stdoutSource = nil
        oldSource?.cancel()
        let old = process
        process = nil
        try? input?.close()
        input = nil
        if let old, old.isRunning {
            let pid = old.processIdentifier
            old.terminate()
            for _ in 0..<15 {
                if !old.isRunning { break }
                usleep(100_000)
            }
            if old.isRunning, pid > 1 {
                kill(pid, SIGKILL)
                for _ in 0..<5 {
                    if !old.isRunning { break }
                    usleep(50_000)
                }
            }
        }
        failAll(L10n.text("引擎连接已关闭。", "Engine connection closed."))
    }
}
