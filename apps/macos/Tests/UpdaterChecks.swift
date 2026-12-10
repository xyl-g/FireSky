import AppKit
import Foundation

@main
enum UpdaterChecksMain {
    @MainActor static func main() throws {
        if let marker = Bundle.main.object(forInfoDictionaryKey: "FireSkyRelaunchMarker") as? String {
            try Data(String(getpid()).utf8).write(to: URL(fileURLWithPath: marker))
            return
        }
        if CommandLine.arguments.dropFirst().first == "--relaunch-child" {
            let app = NSApplication.shared
            app.setActivationPolicy(.prohibited)
            let destination = URL(fileURLWithPath: CommandLine.arguments[2])
            let blocked = CommandLine.arguments[3] == "blocked"
            DispatchQueue.main.async {
                do {
                    try Updater.relaunchApplication(at: destination, exitTimeout: 1.5) {
                        if blocked { Thread.sleep(forTimeInterval: 30) }
                    }
                } catch { fatalError("relaunch failed: \(error)") }
            }
            app.run()
            return
        }
        UpdaterChecks.run()
        if CommandLine.arguments.contains("--relaunch-integration") {
            try UpdaterChecks.checkRelaunch()
        }
    }
}

struct UpdaterChecks {
    static func checkRelaunch() throws {
        let manager = FileManager.default
        let root = manager.temporaryDirectory.appendingPathComponent("firesky-relaunch-\(UUID().uuidString)")
        try manager.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? manager.removeItem(at: root) }
        for mode in ["normal", "blocked"] {
            // A separate bundle checks real Launch Services dispatch without starting the production app.
            let app = root.appendingPathComponent("\(mode) space's test.app")
            let contents = app.appendingPathComponent("Contents")
            let executable = contents.appendingPathComponent("MacOS/RelaunchFixture")
            let marker = root.appendingPathComponent("\(mode).launched")
            try manager.createDirectory(at: executable.deletingLastPathComponent(), withIntermediateDirectories: true)
            try manager.copyItem(at: URL(fileURLWithPath: CommandLine.arguments[0]), to: executable)
            let plist: [String: Any] = [
                "CFBundleExecutable": "RelaunchFixture", "CFBundlePackageType": "APPL",
                "CFBundleIdentifier": "app.firesky.relaunch-test.\(UUID().uuidString)",
                "CFBundleName": "RelaunchFixture", "LSUIElement": true,
                "FireSkyRelaunchMarker": marker.path,
            ]
            try PropertyListSerialization.data(fromPropertyList: plist, format: .xml, options: 0)
                .write(to: contents.appendingPathComponent("Info.plist"))
            let child = Process()
            child.executableURL = URL(fileURLWithPath: CommandLine.arguments[0])
            child.arguments = ["--relaunch-child", app.path, mode]
            child.standardInput = FileHandle.nullDevice
            try child.run()
            if mode == "blocked" {
                Thread.sleep(forTimeInterval: 0.5)
                precondition(child.isRunning, "blocked: fixture did not reach the blocked cleanup")
                precondition(!manager.fileExists(atPath: marker.path), "replacement launched before old process exited")
            }
            let deadline = Date().addingTimeInterval(12)
            while child.isRunning && Date() < deadline { Thread.sleep(forTimeInterval: 0.05) }
            if child.isRunning {
                child.terminate()
                kill(child.processIdentifier, SIGKILL)
                child.waitUntilExit()
                preconditionFailure("\(mode): old process did not exit")
            }
            precondition(child.terminationStatus == 0, "\(mode): old process failed")
            while !manager.fileExists(atPath: marker.path) && Date() < deadline {
                Thread.sleep(forTimeInterval: 0.05)
            }
            precondition(manager.fileExists(atPath: marker.path), "\(mode): replacement app did not launch")
            print("relaunch \(mode): old process exited and replacement app launched")
        }
    }

    static func run() {
        // tag 归一化
        precondition(Updater.normalizeTag("v1.5.0") == "1.5.0")
        precondition(Updater.normalizeTag("1.5.0") == "1.5.0")
        precondition(Updater.normalizeTag("v2.0") == "2.0")
        // 语义化版本比较（逐段数值，缺失段补 0）
        precondition(Updater.compareVersions("1.5.0", "1.4.0") == .orderedDescending)
        precondition(Updater.compareVersions("1.4.0", "1.4.0") == .orderedSame)
        precondition(Updater.compareVersions("1.4", "1.4.0") == .orderedSame)
        precondition(Updater.compareVersions("1.10.0", "1.9.9") == .orderedDescending)
        precondition(Updater.compareVersions("2.0.0", "1.9.9") == .orderedDescending)
        // 资产名匹配
        precondition(Updater.assetName(version: "1.5.0", architecture: "arm64")
                     == "FireSky-1.5.0-macos-arm64.dmg")
        // 架构探测（本机 arm64 或 x86_64 之一）
        let architecture = Updater.machineArchitecture()
        precondition(architecture == "arm64" || architecture == "x86_64", architecture)
        // release 解析：正常 + 架构资产缺失 + 草稿 + 校验和地址
        let release: [String: Any] = [
            "tag_name": "v1.5.0",
            "body": "更新说明\n第二行",
            "assets": [
                ["name": "FireSky-1.5.0-macos-arm64.dmg",
                 "browser_download_url": "https://github.com/xyl-g/FireSky/releases/download/v1.5.0/FireSky-1.5.0-macos-arm64.dmg",
                 "size": 210_000_000],
                ["name": "SHA256SUMS.txt",
                 "browser_download_url": "https://github.com/xyl-g/FireSky/releases/download/v1.5.0/SHA256SUMS.txt"],
            ],
        ]
        let parsed = Updater.parseRelease(release, architecture: "arm64")
        precondition(parsed?.version == "1.5.0")
        precondition(parsed?.notes.hasPrefix("更新说明") == true)
        precondition(parsed?.assetBytes == 210_000_000)
        precondition(parsed?.checksumURL != nil)
        precondition(parsed?.assetURL.absoluteString.contains("/releases/download/") == true)
        precondition(Updater.parseRelease(release, architecture: "x86_64") == nil)
        var draft = release
        draft["draft"] = true
        precondition(Updater.parseRelease(draft, architecture: "arm64") == nil)
        var prerelease = release
        prerelease["prerelease"] = true
        precondition(Updater.parseRelease(prerelease, architecture: "arm64") == nil)
        var tampered = release
        tampered["tag_name"] = "v../../etc"
        precondition(Updater.parseRelease(tampered, architecture: "arm64") == nil)
        // SHA256SUMS.txt 行解析与真实文件哈希一致
        let sums = "abc123  FireSky-1.4.0-macos-arm64.dmg\n\nde4d3f2a  FireSky-1.5.0-macos-arm64.dmg\n"
        let rows = sums.split(separator: "\n").compactMap { line -> String? in
            let parts = line.split(separator: " ", omittingEmptySubsequences: true)
            guard parts.count >= 2 else { return nil }
            let name = parts[1].trimmingCharacters(in: CharacterSet(charactersIn: "*"))
            return name == "FireSky-1.5.0-macos-arm64.dmg" ? String(parts[0]) : nil
        }
        precondition(rows == ["de4d3f2a"])
        let payload = Data("firesky".utf8)
        let temporary = URL(fileURLWithPath: NSTemporaryDirectory())
            .appendingPathComponent("firesky-updater-check-\(UUID().uuidString)")
        try? payload.write(to: temporary)
        if let digest = try? Updater.sha256(of: temporary) {
            precondition(digest == "a4dcddaefc731b421ab6b7ac4b119dfc02f68a4f10bddfa14dd39fc83205b97d",
                         digest)
        }
        try? FileManager.default.removeItem(at: temporary)
        // 代理配置解析：无环境变量时保持 nil（默认走 macOS 系统代理）；HTTP(S) 补全 HTTPS 键；SOCKS 仅配 SOCKS。
        precondition(Updater.proxyDictionary(environment: [:]) == nil)
        precondition(Updater.proxyDictionary(environment: ["HTTPS_PROXY": "  "]) == nil)
        let httpProxy = Updater.proxyDictionary(environment: ["HTTPS_PROXY": "http://127.0.0.1:7890"])
        precondition(httpProxy != nil)
        precondition((httpProxy?[kCFNetworkProxiesHTTPEnable as String] as? Bool) == true)
        precondition((httpProxy?["HTTPSEnable"] as? Bool) == true)
        precondition((httpProxy?["HTTPSProxy"] as? String) == "127.0.0.1")
        precondition((httpProxy?["HTTPSPort"] as? Int) == 7890)
        let bareProxy = Updater.proxyDictionary(environment: ["https_proxy": "127.0.0.1:7890"])
        precondition((bareProxy?["HTTPSEnable"] as? Bool) == true)
        precondition((bareProxy?["HTTPSProxy"] as? String) == "127.0.0.1")
        precondition((bareProxy?["HTTPSPort"] as? Int) == 7890)
        let socksProxy = Updater.proxyDictionary(environment: ["ALL_PROXY": "socks5://127.0.0.1:7891"])
        precondition((socksProxy?["SOCKSEnable"] as? Bool) == true)
        precondition((socksProxy?["SOCKSProxy"] as? String) == "127.0.0.1")
        precondition((socksProxy?["SOCKSPort"] as? Int) == 7891)
        precondition(socksProxy?["HTTPSEnable"] == nil)
        let boolSizeRelease: [String: Any] = [
            "tag_name": "v1.5.0",
            "assets": [[
                "name": "FireSky-1.5.0-macos-arm64.dmg",
                "browser_download_url": "https://github.com/xyl-g/FireSky/releases/download/v1.5.0/FireSky-1.5.0-macos-arm64.dmg",
                "size": NSNumber(value: true),
            ]],
        ]
        precondition(Updater.parseRelease(boolSizeRelease, architecture: "arm64")?.assetBytes == 0)
        // CRLF、制表符、二进制 `*` 前缀与相对目录路径前缀校验和解析
        let validHash = String(repeating: "a4dcddae", count: 8)
        let crlfSums = "deadbeef  other-archive\r\n\(validHash.uppercased())\t*./dist/FireSky-1.5.0-macos-arm64.dmg\r\n"
        precondition(Updater.checksumRow(in: crlfSums, assetName: "FireSky-1.5.0-macos-arm64.dmg") == validHash)
        precondition(Updater.checksumRow(in: crlfSums, assetName: "FireSky-1.5.0-macos-x86_64.dmg") == nil)
        // 路径穿越与非 443 端口校验
        let dotdotAsset = URL(string: "https://github.com/xyl-g/FireSky/releases/download/../../../../attacker/repo/releases/download/v1.0/a.dmg")!
        precondition(!Updater.isTrustedReleaseAssetURL(dotdotAsset))
        let portAsset = URL(string: "https://github.com:8443/xyl-g/FireSky/releases/download/v1.5.0/a.dmg")!
        precondition(!Updater.isTrustedReleaseAssetURL(portAsset))
        precondition(!Updater.isTrustedGitHubRedirectURL(portAsset))
        let validRedirect = URL(string: "https://release-assets.githubusercontent.com/some/path?sig=abc")!
        precondition(Updater.isTrustedGitHubRedirectURL(validRedirect))
    }
}
