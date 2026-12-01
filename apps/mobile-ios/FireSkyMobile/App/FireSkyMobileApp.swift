import SwiftUI

/// FireSkyMobile App 壳（FireSkyApp.swift 迁移）。
@main
struct FireSkyMobileApp: App {
    @Environment(\.scenePhase) private var scenePhase
    @StateObject private var store: Store

    init() {
        let store = Store()
        Self.applyUITestLaunchOverrides(to: store)
        _store = StateObject(wrappedValue: store)
    }

    private static func applyUITestLaunchOverrides(to store: Store) {
        let args = ProcessInfo.processInfo.arguments
        guard args.contains("-UITestMockMode") else { return }

        func argValue(_ flag: String) -> String? {
            guard let idx = args.firstIndex(of: flag), args.indices.contains(idx + 1) else { return nil }
            return args[idx + 1]
        }

        if let theme = argValue("-UITestTheme")?.lowercased(),
           ["light", "dark", "system"].contains(theme) {
            store.appearance = theme
        }
        if let pageArg = argValue("-UITestPage")?.lowercased() {
            switch pageArg {
            case "workbench", "point": store.page = .point
            case "data": store.page = .data
            case "history": store.page = .history
            case "settings": store.page = .settings
            default: break
            }
        }
        if let modeArg = argValue("-UITestMode")?.lowercased(),
           ["point", "regional", "nowcast"].contains(modeArg) {
            store.workbenchMode = modeArg
        }
        if let tabArg = argValue("-UITestTab"), !tabArg.isEmpty {
            store.resultTab = tabArg
            store.nowcastResultTab = tabArg
        }
        if let diagArg = argValue("-UITestDiagnostics")?.lowercased() {
            let open = diagArg == "1" || diagArg == "true"
            store.showPointDiagnostics = open && store.activeWorkbenchMode == .point
            store.showNowcastDiagnostics = open && store.activeWorkbenchMode == .nowcast
        }
    }

    var body: some Scene {
        WindowGroup {
            RootView()
                .environmentObject(store)
                .environment(\.locale, store.appLocale)
                .tint(warm)
                .preferredColorScheme(store.appearance == "dark" ? .dark : store.appearance == "light" ? .light : nil)
        }
        .onChange(of: scenePhase) { phase in
            if phase == .active, !store.online, !store.busy, !store.probingDownloads {
                Task { await store.connect() }
            }
        }
    }
}

struct RootView: View {
    @EnvironmentObject private var store: Store
    @State private var tab: Page = .point
    @AppStorage("appLanguage") private var appLanguage = "system"

    var body: some View {
        let _ = appLanguage
        TabView(selection: $tab) {
            PointWorkbenchView()
                .tabItem { Label(L10n.navPoint, systemImage: "location.circle") }
                .tag(Page.point)
            InventoryView()
                .tabItem { Label(L10n.navData, systemImage: "externaldrive") }
                .tag(Page.data)
            HistoryView()
                .tabItem { Label(L10n.navHistory, systemImage: "clock.arrow.circlepath") }
                .tag(Page.history)
            SettingsView()
                .tabItem { Label(L10n.navSettings, systemImage: "gearshape") }
                .tag(Page.settings)
        }
        .environment(\.timeZone, TimeZone(identifier: store.timezone) ?? .current)
        .safeAreaInset(edge: .top, spacing: 0) {
            if store.busy && tab != .point {
                RunningTaskTopBar()
            }
        }
        .onAppear { tab = store.page }
        .onChange(of: tab) { newTab in
            store.page = newTab
            if newTab == .data {
                Task {
                    await store.loadInventory()
                    store.loadTerrain()
                }
            }
            if newTab == .history { store.loadTaskHistory() }
            if newTab == .settings {
                Task {
                    await store.refreshCAMSConfiguration()
                    await store.loadRetentionSettings()
                    await store.loadDataSyncSettings()
                }
            }
        }
        .onChange(of: store.page) { newPage in
            if tab != newPage { tab = newPage }
        }
        .sheet(isPresented: $store.showPreflight, onDismiss: {
            if store.checking || store.session != nil && !store.busy { store.closePreflight() }
        }) { PreflightView().tint(warm).interactiveDismissDisabled(store.busy) }
        .sheet(isPresented: $store.showMapPicker) { MapPickerSheet() }
        .alert(L10n.text("需要配置 CAMS Key", "CAMS Key Required"), isPresented: $store.showCAMSReminder) {
            Button(L10n.text("查看教程并配置", "Setup Guide")) { store.openCAMSSetup() }
            Button(L10n.text("稍后", "Later"), role: .cancel) {}
        } message: {
            Text("\(store.camsConfigurationDescription)\n\(L10n.text("已有本地数据仍可使用。", "Existing local data remains usable."))")
        }
        .task { await store.connect() }
    }
}

private struct RunningTaskTopBar: View {
    @EnvironmentObject private var store: Store

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 8) {
                ProgressView().controlSize(.small)
                VStack(alignment: .leading, spacing: 1) {
                    Text(store.status)
                        .font(.caption.weight(.medium))
                        .lineLimit(1)
                    if store.percent > 0 {
                        Text(String(format: "%.0f%%", store.percent))
                            .font(.caption2.monospacedDigit())
                            .foregroundStyle(.secondary)
                    }
                }
                Spacer(minLength: 4)
                Button(L10n.text("返回", "Return")) {
                    store.page = .point
                }
                .font(.caption.weight(.semibold))
                .foregroundStyle(warm)
                .frame(minWidth: 44, minHeight: 44)
                Button(L10n.cancel, role: .destructive) {
                    store.cancel()
                }
                .font(.caption.weight(.medium))
                .foregroundStyle(fsDanger)
                .frame(minWidth: 44, minHeight: 44)
            }
            .padding(.horizontal, 14)
            Divider().opacity(0.45)
        }
        .background(.regularMaterial)
    }
}
