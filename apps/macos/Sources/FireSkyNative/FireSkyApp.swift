import AppKit
import SwiftUI
import UserNotifications

@main
struct FireSkyApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var delegate
    @Environment(\.openWindow) private var openWindow
    @StateObject private var store = Store()

    init() {
        try? EngineClient.configureBundleEnvironmentIfNeeded()
    }
    @StateObject private var updater = Updater()
    @StateObject private var reminders = ReminderCenter()
    @StateObject private var localServer = LocalServerController()
    var body: some Scene {
        Window("FireSky", id: "main") {
            WorkbenchRootView().environmentObject(store)
                .environmentObject(updater)
                .environmentObject(reminders)
                .environmentObject(localServer)
                .environment(\.locale, store.appLocale)
                .onAppear {
                    let appDelegate = delegate
                    appDelegate.store = store
                    appDelegate.localServer = localServer
                    appDelegate.reminders = reminders
                    updater.prepareForRelaunch = { [weak appDelegate] in
                        appDelegate?.beginUpdaterRelaunch()
                    }
                    delegate.openMainWindow = { [openWindow] in
                        openWindow(id: "main")
                    }
                    delegate.mainWindow = NSApp.windows.first(where: { $0.canBecomeMain && !$0.isSheet && $0.styleMask.contains(.titled) })
                    delegate.scheduleSnapshot()
                    localServer.refreshTokenPreview(workspace: store.workspace)
                    if !store.isSnapshotRun && localServer.autoStart && !localServer.running && !localServer.starting {
                        localServer.start(workspace: store.workspace, customEngineBinary: store.engineBinary)
                    }
                }
        }
        .windowStyle(.hiddenTitleBar)
        .defaultSize(width: 1440, height: 900)
        .commands {
            CommandGroup(replacing: .newItem) {
                // UX #5：⌘1-5 切页不再被全局 busy 锁死；任务继续，顶栏可见进度。
                Button(L10n.t("单点预测")) { store.page = .point }
                    .keyboardShortcut("1")
                Button(L10n.t("区域预测")) { store.page = .regional }
                    .keyboardShortcut("2")
                Button(L10n.t("卫星实况")) { store.page = .nowcast }
                    .keyboardShortcut("3")
                Button(L10n.t("数据管理")) { store.page = .data }
                    .keyboardShortcut("4")
                Button(L10n.t("任务历史")) { store.page = .history }
                    .keyboardShortcut("5")
            }
            CommandGroup(replacing: .appSettings) {
                Button(L10n.text("设置…", "Settings…")) { store.page = .settings }.keyboardShortcut(",")
                Button(L10n.text("检查更新…", "Check for Updates…")) {
                    store.showUpdateSheet = true
                    updater.checkForUpdates(interactive: true)
                }
            }
            CommandGroup(after: .toolbar) {
                Button(L10n.t(store.sidebarVisible ? "隐藏侧栏" : "显示侧栏")) {
                    store.sidebarVisible.toggle()
                }
                .keyboardShortcut("\\", modifiers: .command)
            }
            CommandMenu(L10n.text("操作", "Actions")) {
                Button(L10n.text("开始预测 / 刷新", "Start Forecast / Refresh")) {
                    switch store.page {
                    case .point, .regional, .nowcast:
                        store.beginCheck()
                    case .data:
                        Task {
                            await store.loadInventory()
                            store.loadTerrain()
                        }
                    case .history:
                        store.loadTaskHistory()
                    case .settings:
                        Task {
                            await store.refreshCAMSConfiguration()
                            await store.refreshDataSyncState()
                            store.refreshHelperStatus()
                        }
                    }
                }
                .keyboardShortcut("r", modifiers: .command)
                .disabled(!store.online || (store.busy && [.point, .regional, .nowcast].contains(store.page)))

                Button(L10n.text("搜索地点或城市", "Focus Location / City Search")) {
                    if store.page == .regional {
                        store.showRegionalInspector = true
                    } else if store.page != .point && store.page != .nowcast {
                        store.page = .point
                    }
                    store.focusSearchTrigger += 1
                }
                .keyboardShortcut("f", modifiers: .command)

                Button(L10n.t("复制摘要")) {
                    if store.resultKind == .point, store.result != nil {
                        SummaryExport.copy(SummaryExport.summaryText(store: store, comparison: store.pointComparison))
                        store.status = L10n.text("已复制观测摘要", "Copied forecast summary")
                    }
                }
                .keyboardShortcut("e", modifiers: .command)
                .disabled(store.result == nil || store.resultKind != .point)

                Divider()

                Button(L10n.t("取消当前任务")) {
                    store.cancelActiveTask()
                }
                .keyboardShortcut(".", modifiers: .command)
                .disabled(!store.hasActiveWork)
            }
        }
    }
}

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate, UNUserNotificationCenterDelegate, NSMenuDelegate {
    weak var store: Store?
    weak var localServer: LocalServerController?
    weak var reminders: ReminderCenter?
    weak var mainWindow: NSWindow?
    var openMainWindow: (() -> Void)?
    private var statusItem: NSStatusItem?
    private var syncNotificationObserver: NSObjectProtocol?
    private var scheduled = false
    /// v1.9.7 退出守卫防循环：用户本轮已确认过「继续运行」的时间戳——
    /// 系统注销/关机会反复发起 terminate，不再每次都弹确认框（5s 内
    /// 只问一次）；用户选择「仍要退出」后置位强制标志，任何后续
    /// terminate 直接放行，杜绝确认框循环。
    private var lastConfirmTime: Date?
    private var forceTerminate = false
    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.activate(ignoringOtherApps: true)
        if Bundle.main.bundleURL.pathExtension == "app" {
            UNUserNotificationCenter.current().delegate = self
        }
        // Intel CI cold start: SwiftUI .onAppear can fail to fire on older
        // macOS runner images; schedule here too (idempotent via `scheduled`).
        scheduleSnapshot()
        // v1.9.7 启动兜底：8s 后仍无可见窗口则强制前置主窗口——修复极端
        // 情况下“界面没出来”（应用在跑、窗口不可见）导致的观感卡死。
        // v1.9.8 走查：快照/夹具运行（CI 冒烟）延迟出窗是预期行为，跳过
        // 兜底，避免与截图流程竞争窗口状态。
        if ProcessInfo.processInfo.environment["FIRESKY_NATIVE_SNAPSHOT"] == nil {
            setupStatusItem()
            syncNotificationObserver = DistributedNotificationCenter.default().addObserver(
                forName: Notification.Name("com.firesky.sync.completed"),
                object: nil,
                queue: .main
            ) { [weak self] notification in
                let userInfo = notification.userInfo
                let workspace = userInfo?["workspace"] as? String ?? ""
                let id = userInfo?["id"] as? String ?? ""
                Task { @MainActor [weak self] in
                    guard let self, let store = self.store, workspace == store.workspace else { return }
                    store.refreshHelperStatus()
                    Task { await store.refreshDataSyncState() }
                    // Authenticate unprivileged DistributedNotificationCenter messages against
                    // the verified 0600 on-disk helper-status.json written by FireSkySyncHelper.
                    guard !id.isEmpty,
                          (store.helperStatus["last_run_utc"] as? String) == id,
                          let outcome = store.helperStatus["outcome"] as? String,
                          outcome == "synced" || outcome == "failed" else {
                        return
                    }
                    let summary = (store.helperStatus["summary"] as? String)?
                        .trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                    let errText = (store.helperStatus["error"] as? String)?
                        .trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                    let verifiedBody: String
                    if outcome == "failed", !errText.isEmpty, !summary.contains(errText) {
                        verifiedBody = String(L10n.text("后台同步失败：\(errText)", "Background sync failed: \(errText)").prefix(256))
                    } else {
                        verifiedBody = String(summary.prefix(256))
                    }
                    guard !verifiedBody.isEmpty else { return }
                    let verifiedTitle = L10n.text("FireSky 数据同步", "FireSky Data Sync")
                    self.reminders?.deliverSyncNotification(id: id, title: verifiedTitle, body: verifiedBody)
                }
            }
            DispatchQueue.main.asyncAfter(deadline: .now() + 8) { [weak self] in
                guard let self,
                      NSApp.windows.first(where: { self.isMainWorkbenchWindow($0) && $0.isVisible }) == nil
                else { return }
                self.showMainWindow()
            }
        }
        // 从挂载的磁盘映像（DMG）启动时提供安装到「应用程序」的引导；
        // 快照/夹具与常规路径启动不受影响。
        if ProcessInfo.processInfo.environment["FIRESKY_NATIVE_SNAPSHOT"] == nil,
           Bundle.main.bundlePath.hasPrefix("/Volumes/") {
            DispatchQueue.main.async { self.promptInstallToApplications() }
        }
    }

    private func setupStatusItem() {
        guard statusItem == nil else { return }
        let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
        if let button = item.button {
            if let image = NSImage(systemSymbolName: "sun.horizon.fill", accessibilityDescription: "FireSky") {
                image.isTemplate = true
                button.image = image
            } else {
                button.title = "FS"
            }
            button.toolTip = "FireSky"
        }
        let menu = NSMenu()
        menu.delegate = self
        item.menu = menu
        statusItem = item
    }

    nonisolated func menuNeedsUpdate(_ menu: NSMenu) {
        MainActor.assumeIsolated {
            rebuildStatusMenu(menu)
        }
    }

    private func rebuildStatusMenu(_ menu: NSMenu) {
        menu.removeAllItems()
        let statusTitle: String
        if store?.dataSyncRunning == true {
            statusTitle = L10n.text("后台同步进行中…", "Background sync running…")
        } else if let server = localServer, server.running {
            statusTitle = L10n.text("本地服务运行中（端口 \(server.port)）", "Local server running (port \(server.port))")
        } else if store?.helperLoaded == true {
            statusTitle = L10n.text("后台同步助手运行中", "Sync helper active")
        } else {
            statusTitle = L10n.text("FireSky 后台运行中", "FireSky running in background")
        }
        let statusEntry = NSMenuItem(title: statusTitle, action: nil, keyEquivalent: "")
        statusEntry.isEnabled = false
        menu.addItem(statusEntry)
        menu.addItem(.separator())

        let showItem = NSMenuItem(
            title: L10n.text("打开 FireSky 主窗口", "Open FireSky Window"),
            action: #selector(showMainWindowAction),
            keyEquivalent: ""
        )
        showItem.target = self
        menu.addItem(showItem)

        let syncItem = NSMenuItem(
            title: L10n.text("立即同步数据", "Sync Data Now"),
            action: #selector(syncNowAction),
            keyEquivalent: ""
        )
        syncItem.target = self
        syncItem.isEnabled = (store?.online == true && store?.busy == false && store?.dataSyncRunning == false && store?.dataSyncEnabled == true)
        menu.addItem(syncItem)

        menu.addItem(.separator())
        let quitItem = NSMenuItem(
            title: L10n.text("退出 FireSky", "Quit FireSky"),
            action: #selector(quitAppAction),
            keyEquivalent: "q"
        )
        quitItem.target = self
        menu.addItem(quitItem)
    }

    private func isMainWorkbenchWindow(_ window: NSWindow) -> Bool {
        window.canBecomeMain && !window.isSheet && window.styleMask.contains(.titled)
    }

    func showMainWindow() {
        NSApp.activate(ignoringOtherApps: true)
        if let miniaturized = NSApp.windows.first(where: { isMainWorkbenchWindow($0) && $0.isMiniaturized }) {
            miniaturized.deminiaturize(nil)
            miniaturized.makeKeyAndOrderFront(nil)
            mainWindow = miniaturized
            return
        }
        if let visible = NSApp.windows.first(where: { isMainWorkbenchWindow($0) && $0.isVisible }) {
            visible.makeKeyAndOrderFront(nil)
            mainWindow = visible
            return
        }
        openMainWindow?()
        NSApp.activate(ignoringOtherApps: true)
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            NSApp.activate(ignoringOtherApps: true)
            if let window = NSApp.windows.first(where: { self.isMainWorkbenchWindow($0) }) {
                window.deminiaturize(nil)
                window.makeKeyAndOrderFront(nil)
                self.mainWindow = window
            }
        }
    }

    @objc private func showMainWindowAction() {
        showMainWindow()
    }

    @objc private func syncNowAction() {
        store?.runDataSyncNow()
    }

    @objc private func quitAppAction() {
        NSApp.terminate(nil)
    }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        showMainWindow()
        return false
    }

    /// DMG 内双击启动的安装引导：
    /// - 「应用程序」已有相同或更新版本 → 提供打开已装版本；
    /// - 否则提示安装：旧版本移入废纸篓后跨卷拷贝新版本并重新打开。
    /// AppKit 没有 Finder 式跨卷 move API，copyItem + 重新打开是确定性行为；
    /// 无写权限（非管理员）时提示手动拖拽而不是静默失败。
    private func promptInstallToApplications() {
        let fileManager = FileManager.default
        let appsDirectory = fileManager.urls(for: .applicationDirectory, in: .localDomainMask)[0]
        let destination = appsDirectory.appendingPathComponent("FireSky.app")
        let currentVersion = Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? ""
        let installedVersion = Bundle(url: destination)?.infoDictionary?["CFBundleShortVersionString"] as? String
        if let installed = installedVersion,
               Updater.compareVersions(installed, currentVersion) != .orderedAscending {
            let alert = NSAlert()
            alert.messageText = L10n.text("从磁盘映像启动了 FireSky", "FireSky Launched from Disk Image")
            alert.informativeText = L10n.text(
                "「应用程序」中已安装相同或更新版本（\(installed)）。打开已安装版本并退出这份磁盘映像副本？",
                "An equal or newer version (\(installed)) is already installed in Applications. Open the installed copy and quit this disk-image instance?"
            )
            alert.addButton(withTitle: L10n.text("打开已安装版本", "Open Installed App"))
            alert.addButton(withTitle: L10n.text("保持现状", "Keep Current"))
            if alert.runModal() == .alertFirstButtonReturn {
                NSWorkspace.shared.openApplication(at: destination, configuration: .init()) { _, error in
                    guard error == nil else { return }
                    DispatchQueue.main.async {
                        NSApp.terminate(nil)
                    }
                }
            }
            return
        }
        let alert = NSAlert()
        alert.messageText = L10n.text("将 FireSky 安装到「应用程序」文件夹？", "Move FireSky to Applications?")
        alert.informativeText = L10n.text(
            "当前应用还在磁盘映像里运行。安装后可从启动台正常打开；设置与已下载数据不受影响。",
            "FireSky is running from a mounted disk image. Installing into Applications lets you launch it normally; settings and downloaded data are preserved."
        )
        alert.addButton(withTitle: L10n.text("安装到「应用程序」", "Install in Applications"))
        alert.addButton(withTitle: L10n.text("保持现状", "Not Now"))
        guard alert.runModal() == .alertFirstButtonReturn else { return }
        var trashedURL: NSURL?
        do {
            if (try? fileManager.attributesOfItem(atPath: destination.path)) != nil {
                // 旧版本（或悬空软链）先移入废纸篓，拷贝失败时可清理残余并回滚。
                try fileManager.trashItem(at: destination, resultingItemURL: &trashedURL)
            }
            try fileManager.copyItem(at: Bundle.main.bundleURL, to: destination)
            try Updater.relaunchApplication(at: destination) { beginUpdaterRelaunch() }
        } catch {
            if let backup = trashedURL as URL? {
                if (try? fileManager.attributesOfItem(atPath: destination.path)) != nil {
                    try? fileManager.removeItem(at: destination)
                }
                try? fileManager.moveItem(at: backup, to: destination)
            }
            let failure = NSAlert()
            failure.messageText = L10n.text("安装未完成", "Installation Incomplete")
            failure.informativeText = L10n.text(
                "无法拷贝到「应用程序」：\(error.localizedDescription)。可将磁盘映像里的 FireSky 拖到「应用程序」文件夹完成手动安装。",
                "Could not copy FireSky into Applications: \(error.localizedDescription). You can drag FireSky into Applications manually."
            )
            failure.runModal()
        }
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        ProcessInfo.processInfo.environment["FIRESKY_NATIVE_SNAPSHOT"] != nil
    }
    /// UX #12：仍有任务在运行时退出需要显式确认；快照/夹具运行直接放行。
    /// v1.9.7：确认过「继续运行」后 5s 内不再重复弹窗（注销/关机重试场景）；
    /// 「仍要退出」后强制放行后续 terminate，修复确认框循环。
    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        if forceTerminate { return .terminateNow }
        guard let store, !store.isSnapshotRun, store.hasActiveWork else { return .terminateNow }
        if let last = lastConfirmTime, Date().timeIntervalSince(last) < 5 {
            return .terminateCancel
        }
        let alert = NSAlert()
        alert.messageText = L10n.text("任务仍在运行，确定退出？", "A Task Is Still Running — Quit FireSky?")
        alert.informativeText = L10n.text(
            "当前状态：\(store.status)。退出会中断正在进行的预测、下载或同步；已完成的上一份有效结果不会丢失。",
            "Current status: \(store.status). Quitting interrupts active forecasts, downloads, or sync; previously completed results remain intact."
        )
        alert.alertStyle = .warning
        alert.addButton(withTitle: L10n.text("继续运行", "Keep Running"))
        alert.addButton(withTitle: L10n.text("仍要退出", "Quit Anyway"))
        lastConfirmTime = Date()
        let choice = alert.runModal()
        if choice == .alertSecondButtonReturn {
            forceTerminate = true
            return .terminateNow
        }
        return .terminateCancel
    }
    nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter,
                                            willPresent notification: UNNotification,
                                            withCompletionHandler completionHandler: @escaping (UNNotificationPresentationOptions) -> Void) {
        if #available(macOS 11.0, *) {
            completionHandler([.banner, .sound])
        } else {
            completionHandler([.alert, .sound])
        }
    }
    nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter,
                                            didReceive response: UNNotificationResponse,
                                            withCompletionHandler completionHandler: @escaping () -> Void) {
        let isSync = (response.notification.request.content.userInfo["kind"] as? String) == "sync"
            || response.notification.request.identifier.hasPrefix("firesky.sync.")
        Task { @MainActor [weak self] in
            if isSync {
                self?.store?.settingsCategory = .data
                self?.store?.page = .settings
            }
            self?.showMainWindow()
            completionHandler()
        }
    }
    func beginUpdaterRelaunch() {
        forceTerminate = true
        store?.showUpdateSheet = false
        for window in NSApp.windows {
            if let sheet = window.attachedSheet {
                window.endSheet(sheet)
            }
        }
        localServer?.stopAndWait()
        store?.shutdown()
    }
    func applicationWillTerminate(_ notification: Notification) {
        if let observer = syncNotificationObserver {
            DistributedNotificationCenter.default().removeObserver(observer)
            syncNotificationObserver = nil
        }
        if let statusItem {
            NSStatusBar.system.removeStatusItem(statusItem)
            self.statusItem = nil
        }
        localServer?.stopAndWait()
        store?.shutdown()
    }
    func scheduleSnapshot() {
        guard !scheduled, let path = ProcessInfo.processInfo.environment["FIRESKY_NATIVE_SNAPSHOT"] else { return }
        scheduled = true
        Task {
            let env = ProcessInfo.processInfo.environment
            if let width = env["FIRESKY_NATIVE_WIDTH"].flatMap(Double.init),
               let height = env["FIRESKY_NATIVE_HEIGHT"].flatMap(Double.init),
               width >= 1120, height >= 720, width <= 2560, height <= 1600 {
                NSApp.windows.first(where: { $0.isVisible })?.setContentSize(NSSize(width: width, height: height))
            }
            try? await Task.sleep(for: .seconds(5))
            if ProcessInfo.processInfo.environment["FIRESKY_NATIVE_PREFLIGHT"] == "1" {
                store?.metadataReady = true
                store?.beginCheck()
                try? await Task.sleep(for: .seconds(4))
            }
            var base = NSApp.windows.first(where: { $0.isVisible })
            if base == nil {
                // Cold-start fallback: order the first window front and recheck.
                NSApp.windows.first?.makeKeyAndOrderFront(nil)
                try? await Task.sleep(for: .seconds(2))
                base = NSApp.windows.first(where: { $0.isVisible })
            }
            guard let base else {
                NSApp.terminate(nil)
                return
            }
            let window = base.attachedSheet ?? base
            guard
                  let view = window.contentView,
                  let bitmap = view.bitmapImageRepForCachingDisplay(in: view.bounds) else {
                NSApp.terminate(nil)
                return
            }
            view.cacheDisplay(in: view.bounds, to: bitmap)
            if let data = bitmap.representation(using: .png, properties: [:]) {
                try? data.write(to: URL(fileURLWithPath: path))
            }
            if base.attachedSheet != nil {
                store?.closePreflight()
                try? await Task.sleep(for: .milliseconds(250))
            }
            NSApp.terminate(nil)
        }
    }
}
