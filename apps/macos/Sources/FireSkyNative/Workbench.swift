import AppKit
import CoreFoundation
import SwiftUI

// Shared brand accent; used by the workbench and the settings category rail.
let warm = Color(nsColor: NSColor(name: nil) { appearance in
    appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
        ? NSColor(calibratedRed: 1.00, green: 0.61, blue: 0.42, alpha: 1)
        : NSColor(calibratedRed: 0.82, green: 0.35, blue: 0.21, alpha: 1)
})
let coolAccent = Color(nsColor: NSColor(name: nil) { appearance in
    appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
        ? NSColor(calibratedRed: 0.56, green: 0.72, blue: 1.00, alpha: 1)
        : NSColor(calibratedRed: 0.31, green: 0.46, blue: 0.72, alpha: 1)
})
// Trend ratio series colors: same semantics as the Web chart tokens, with macOS palette calibration.
private let coverageColor = Color(nsColor: NSColor(name: nil) { appearance in
    appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
        ? NSColor(calibratedRed: 0.28, green: 0.84, blue: 0.68, alpha: 1)
        : NSColor(calibratedRed: 0.04, green: 0.44, blue: 0.34, alpha: 1)
})
private let illuminationColor = Color(nsColor: NSColor(name: nil) { appearance in
    appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
        ? NSColor(calibratedRed: 1.00, green: 0.76, blue: 0.45, alpha: 1)
        : NSColor(calibratedRed: 0.62, green: 0.40, blue: 0.12, alpha: 1)
})
private let transmissionColor = Color(nsColor: NSColor(name: nil) { appearance in
    appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
        ? NSColor(calibratedRed: 0.25, green: 0.74, blue: 0.97, alpha: 1)
        : NSColor(calibratedRed: 0.04, green: 0.36, blue: 0.56, alpha: 1)
})

struct WorkbenchRootView: View {
    @EnvironmentObject private var store: Store
    @EnvironmentObject private var updater: Updater
    @EnvironmentObject private var reminders: ReminderCenter
    @Environment(\.colorScheme) private var scheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    var body: some View {
        HStack(spacing: 0) {
            if store.sidebarVisible {
                sidebar
                Divider().opacity(0.6)
            }
            VStack(spacing: 0) {
                topbar
                Divider().opacity(0.45)
                Group {
                    if store.page == .data { InventoryView() }
                    else if store.page == .history { NativeTaskHistoryView() }
                    else if store.page == .settings { SettingsView() }
                    else if store.page == .regional { WorkRegionPage() }
                    else { workbench }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        }
        .font(.system(size: 12))
        .environment(\.timeZone, TimeZone(identifier: store.timezone) ?? .current)
        .background {
            ZStack {
                LinearGradient(
                    colors: FSDesign.pageBackground(dark: scheme == .dark),
                    startPoint: .topLeading, endPoint: .bottomTrailing)
                RadialGradient(
                    colors: [FSDesign.ambientGlow(dark: scheme == .dark), Color.clear],
                    center: .topTrailing, startRadius: 120, endRadius: 820)
                RadialGradient(
                    colors: [FSDesign.coolGlow(dark: scheme == .dark), Color.clear],
                    center: .bottomLeading, startRadius: 80, endRadius: 720)
            }
            .ignoresSafeArea()
        }
        .tint(warm)
        .frame(minWidth: 1120, minHeight: 720)
        .preferredColorScheme(store.appearance == "dark" ? .dark : store.appearance == "light" ? .light : nil)
        .sheet(isPresented: $store.showPreflight, onDismiss: {
            if store.checking || store.session != nil && !store.busy { store.closePreflight() }
        }) { PreflightView().tint(warm).interactiveDismissDisabled(store.busy) }
        .sheet(isPresented: $store.showUpdateSheet) {
            UpdateSheetView().tint(warm)
        }
        .sheet(isPresented: $store.showMapPicker) {
            VStack(spacing: 0) {
                HStack {
                    Text(L10n.t("地图选点")).font(.headline)
                    Spacer()
                    Button(L10n.text("完成", "Done")) { store.showMapPicker = false }.keyboardShortcut(.defaultAction)
                }.padding(16)
                ForecastMap(store: store)
            }.frame(width: 900, height: 620)
        }
        .alert(L10n.text("需要配置 CAMS Key", "CAMS Key Required"), isPresented: $store.showCAMSReminder) {
            Button(L10n.text("查看教程并配置", "Setup Guide")) { store.openCAMSSetup() }
            Button(L10n.text("稍后", "Later"), role: .cancel) {}
        } message: {
            Text(L10n.text("\(store.camsConfigurationDescription)\n已有本地数据仍可使用。",
                           "\(store.camsConfigurationDescription)\nExisting local cache remains usable."))
        }
        .task { await store.connect() }
        .onAppear {
            let storeRef = store
            let remindersRef = reminders
            storeRef.onRecentAlertsReceived = { [weak storeRef, weak remindersRef] alerts in
                guard let storeRef, let remindersRef, storeRef.alertNotifyDesktop else { return }
                let key = "firesky.lastDeliveredAlertID"
                let lastSeen = UserDefaults.standard.string(forKey: key) ?? ""
                for alert in alerts {
                    guard let id = alert["id"] as? String, !id.isEmpty else { continue }
                    if id == lastSeen { break }
                    let title = alert["title"] as? String ?? L10n.text("FireSky 火烧云预警", "FireSky Glow Alert")
                    let body = alert["body"] as? String ?? ""
                    remindersRef.deliverImmediate(id: id, title: title, body: body)
                }
                if let newest = alerts.first?["id"] as? String, !newest.isEmpty {
                    UserDefaults.standard.set(newest, forKey: key)
                }
            }
        }
        .task {
            // 启动静默检查更新（默认开，可在设置 → 通用关闭）；仅首次启动检查，关窗重开不重复触发。
            if updater.autoCheck && !store.didScheduleAutoUpdateCheck {
                store.didScheduleAutoUpdateCheck = true
                try? await Task.sleep(for: .seconds(8))
                if !Task.isCancelled, updater.autoCheck {
                    updater.checkForUpdates(interactive: false)
                }
            }
        }
        .onChange(of: store.page) { _, page in
            if page == .regional, store.regionalCamera == nil {
                store.regionalFitVersion += 1
            }
            if page == .data {
                Task {
                    await store.loadInventory()
                    store.loadTerrain()
                }
            }
            if page == .history {
                store.loadTaskHistory()
            }
            if page == .settings { Task { await store.refreshCAMSConfiguration() } }
        }
        .onExitCommand {
            if store.editingRegionOnMap {
                store.editingRegionOnMap = false
            } else if store.hasActiveWork {
                store.cancelActiveTask()
            }
        }
    }

    private var sidebar: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 8) {
                FireSkyMark().frame(width: 28, height: 28)
                VStack(alignment: .leading, spacing: 1) {
                    Text("FireSky").fireSkyFont(size: 15, weight: .semibold, relativeTo: .title3)
                    Text(L10n.text("朝晚霞观测台", "Twilight Workbench"))
                        .fireSkyFont(size: 10, relativeTo: .caption)
                        .foregroundStyle(.secondary)
                }
            }.padding(.leading, 4).padding(.bottom, 14)
            Text(L10n.t("观测工作台")).fireSkyFont(size: 10, weight: .semibold, relativeTo: .caption)
                .foregroundStyle(.secondary).padding(.leading, 4).padding(.bottom, 6)
            ForEach([Page.point, .regional, .nowcast, .data, .history]) { page in
                let selected = store.page == page
                Button {
                    // UX #5：切页不再被全局 busy 锁死；运行中的任务继续，顶栏可见进度。
                    store.page = page
                } label: {
                    HStack(spacing: 8) {
                        Image(systemName: page.symbol).symbolRenderingMode(.hierarchical)
                            .font(.system(size: 14, weight: selected ? .medium : .regular))
                            .foregroundStyle(selected ? warm : Color.primary.opacity(0.68))
                            .frame(width: 20, height: 20)
                        Text(page.title)
                            .fireSkyFont(size: 12.5, weight: selected ? .semibold : .regular)
                            .fixedSize(horizontal: false, vertical: true)
                        Spacer(minLength: 0)
                        if selected {
                            Image(systemName: "chevron.right").font(.system(size: 9.5, weight: .semibold))
                                .foregroundStyle(warm.opacity(0.85))
                        }
                    }
                    .padding(.horizontal, 9).frame(minHeight: 34)
                    .foregroundStyle(selected ? Color.primary : Color.primary.opacity(0.76))
                    .background {
                        RoundedRectangle(cornerRadius: 8)
                            .fill(selected ? warm.opacity(scheme == .dark ? 0.16 : 0.12) : Color.clear)
                    }
                    .overlay(alignment: .leading) {
                        if selected {
                            RoundedRectangle(cornerRadius: 1.5)
                                .fill(warm)
                                .frame(width: 3, height: 16)
                                .padding(.leading, 2)
                        }
                    }
                    .contentShape(RoundedRectangle(cornerRadius: 8))
                }
                .buttonStyle(.plain)
                .padding(.bottom, 2)
                .accessibilityLabel(selected ? L10n.text("\(page.title)，当前页面", "\(page.title), current page") : page.title)
                .accessibilityAddTraits(selected ? .isSelected : [])
            }
            Spacer(minLength: 12)
            Divider().opacity(0.45).padding(.bottom, 8)
            Button {
                store.page = .settings
            } label: {
                HStack(spacing: 8) {
                    Image(systemName: "gearshape")
                        .font(.system(size: 14, weight: store.page == .settings ? .medium : .regular))
                        .foregroundStyle(store.page == .settings ? warm : Color.primary.opacity(0.68))
                        .frame(width: 20, height: 20)
                    Text(L10n.navSettings)
                        .fireSkyFont(size: 12.5, weight: store.page == .settings ? .semibold : .regular)
                    Spacer(minLength: 0)
                    if updater.phase == .available {
                        Circle().fill(Color.green).frame(width: 7, height: 7)
                            .accessibilityLabel(L10n.text("发现新版本 \(updater.info?.version ?? "")", "Update available \(updater.info?.version ?? "")"))
                    }
                }
                .padding(.horizontal, 9).frame(minHeight: 34)
                .foregroundStyle(store.page == .settings ? Color.primary : Color.primary.opacity(0.76))
                .background {
                    RoundedRectangle(cornerRadius: 8)
                        .fill(store.page == .settings ? warm.opacity(scheme == .dark ? 0.16 : 0.12) : Color.clear)
                }
                .overlay(alignment: .leading) {
                    if store.page == .settings {
                        RoundedRectangle(cornerRadius: 1.5)
                            .fill(warm)
                            .frame(width: 3, height: 16)
                            .padding(.leading, 2)
                    }
                }
                .contentShape(RoundedRectangle(cornerRadius: 8))
            }
            .buttonStyle(.plain)
            .accessibilityLabel(store.page == .settings
                                ? L10n.text("设置，当前页面", "Settings, current page")
                                : L10n.navSettings)
            .accessibilityAddTraits(store.page == .settings ? .isSelected : [])
        }
        .padding(.horizontal, 10).padding(.top, 34).padding(.bottom, 12)
        .frame(width: dynamicTypeSize.isAccessibilitySize ? 236 : 176)
        .fireSkySurface(role: .navigation)
    }

    private var appearanceIcon: String {
        switch store.appearance {
        case "light": return "sun.max"
        case "dark": return "moon.fill"
        default: return "circle.lefthalf.filled"
        }
    }

    private var appearanceHelpText: String {
        switch store.appearance {
        case "light": return L10n.text("当前：浅色外观（点击切换深色）", "Light appearance (click for Dark)")
        case "dark": return L10n.text("当前：深色外观（点击跟随系统）", "Dark appearance (click for System)")
        default: return L10n.text("当前：跟随系统外观（点击切换浅色）", "System appearance (click for Light)")
        }
    }

    private var topbar: some View {
        HStack(alignment: .center, spacing: 10) {
            Button {
                withAnimation(reduceMotion ? nil : .easeInOut(duration: 0.22)) {
                    store.sidebarVisible.toggle()
                }
            } label: {
                Image(systemName: "sidebar.left")
                    .font(.system(size: 13, weight: .medium))
                    .frame(width: 26, height: 26)
                    .background(Color.primary.opacity(scheme == .dark ? 0.06 : 0.045),
                                in: RoundedRectangle(cornerRadius: 6))
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .foregroundStyle(.secondary)
            .help(L10n.t(store.sidebarVisible ? "隐藏侧栏" : "显示侧栏"))
            .accessibilityLabel(L10n.t(store.sidebarVisible ? "隐藏侧栏" : "显示侧栏"))

            VStack(alignment: .leading, spacing: 1) {
                Text(store.page.title).fireSkyFont(size: 16, weight: .semibold, relativeTo: .title2)
                // 副标题只在该页面有地点语义时显示；管理页不借用预测地点上下文。
                if store.page.showsLocationSubtitle {
                    Text(store.page == .regional ? store.regionalTitle
                         : "\(store.name) · \(formatLatLon(store.lat, store.lon))")
                        .fireSkyFont(size: 10.5, relativeTo: .caption).foregroundStyle(.secondary).lineLimit(1)
                }
            }
            Spacer(minLength: 8)
            // UX #5：任务运行中切页后，顶栏仍能看到进度与取消入口。
            if store.busy {
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text(store.status).fireSkyFont(size: 11, relativeTo: .caption)
                        .foregroundStyle(.secondary).lineLimit(2)
                        .fixedSize(horizontal: false, vertical: true).frame(maxWidth: 220)
                    Button { store.cancel() } label: { Image(systemName: "xmark.circle") }
                        .buttonStyle(.borderless)
                        .help(L10n.t("取消当前任务"))
                        .accessibilityLabel(L10n.t("取消当前任务"))
                }.workChip()
            }
            if updater.phase == .available, let version = updater.info?.version {
                Button {
                    store.showUpdateSheet = true
                } label: {
                    HStack(spacing: 5) {
                        Circle().fill(Color.green).frame(width: 6, height: 6)
                        Text(L10n.text("新版本 \(version)", "Update \(version)"))
                            .fireSkyFont(size: 11, weight: .medium, relativeTo: .caption)
                    }
                    .padding(.horizontal, 10).padding(.vertical, 5)
                    .background(Color.green.opacity(scheme == .dark ? 0.16 : 0.12), in: Capsule())
                    .overlay { Capsule().strokeBorder(Color.green.opacity(0.32), lineWidth: 1) }
                }
                .buttonStyle(.plain)
                .help(L10n.text("查看新版本详情并更新", "View update details"))
                .accessibilityLabel(L10n.text("发现新版本 \(version)，打开更新说明", "New version \(version) available, open update details"))
            }
            if !store.online {
                Button {
                    Task { await store.connect() }
                } label: {
                    HStack(spacing: 5) {
                        Circle().fill(Color.orange).frame(width: 6, height: 6)
                        Text(L10n.t("引擎未连接"))
                            .fireSkyFont(size: 11, weight: .medium, relativeTo: .caption)
                    }
                    .padding(.horizontal, 9).padding(.vertical, 5)
                    .background(Color.orange.opacity(0.14), in: Capsule())
                }
                .buttonStyle(.plain)
                .help(L10n.t("点击重新连接引擎"))
                .accessibilityLabel(L10n.t("引擎未连接，点击重新连接"))
            }
            Button {
                store.cycleAppearance()
            } label: {
                Image(systemName: appearanceIcon)
                    .font(.system(size: 12.5, weight: .medium))
                    .frame(width: 26, height: 26)
                    .background(Color.primary.opacity(scheme == .dark ? 0.06 : 0.045),
                                in: RoundedRectangle(cornerRadius: 6))
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .foregroundStyle(.secondary)
            .help(appearanceHelpText)
            .accessibilityLabel(appearanceHelpText)
        }
        .padding(.leading, store.sidebarVisible ? 14 : 74)
        .padding(.trailing, 14)
        .padding(.vertical, 6)
        .frame(minHeight: 46)
        .fireSkySurface(role: .navigation)
    }

    private var startAccessibilityHint: String {
        if store.busy { return L10n.t("当前有任务正在进行，完成或取消后可开始新预测。") }
        if !store.online { return L10n.t("引擎未连接，请重新连接后再开始。") }
        return L10n.t("先预检本地数据，确认后开始预测。")
    }

    private var workbench: some View {
        Group {
            if dynamicTypeSize.isAccessibilitySize {
                ScrollView {
                    VStack(alignment: .leading, spacing: 10) {
                        WorkLocationView()
                        WorkParametersView()
                        workbenchActions
                        workbenchResults
                    }
                    .frame(maxWidth: .infinity, alignment: .topLeading)
                    .padding(.horizontal, 14).padding(.vertical, 10)
                }
                .defaultScrollAnchor(.top)
                .scrollIndicators(.hidden)
            } else {
                HStack(alignment: .top, spacing: 12) {
                    workbenchControls
                    workbenchResults
                }
                .padding(.leading, 14).padding(.trailing, 14)
                .padding(.top, 10).padding(.bottom, 12)
            }
        }
    }

    private var workbenchControls: some View {
        VStack(spacing: 14) {
            ScrollView {
                VStack(spacing: 14) {
                    WorkLocationView()
                    WorkParametersView()
                }
                .padding(.horizontal, 6)
                .padding(.top, 2)
                .padding(.bottom, 8)
            }
            .padding(.horizontal, -6)
            .padding(.top, -2)
            .defaultScrollAnchor(.top)
            .scrollIndicators(.hidden)
            workbenchActions
        }
        .frame(width: 310)
    }

    private var workbenchActions: some View {
        let staleHighlight = store.resultParametersStale && !store.busy && store.online
        return VStack(spacing: 10) {
            Button { store.beginCheck() } label: {
                HStack(spacing: 6) {
                    if staleHighlight {
                        Circle()
                            .fill(scheme == .dark ? Color(0x14, 0x14, 0x14) : Color.white)
                            .frame(width: 6, height: 6)
                    }
                    Text(staleHighlight
                         ? L10n.text(store.page == .nowcast ? "按新参数开始实况 ●" : "按新参数预测 ●",
                                     store.page == .nowcast ? "Start Nowcast ●" : "Re-run Forecast ●")
                         : L10n.text(store.page == .nowcast ? "开始实况分析" : "开始预测",
                                     store.page == .nowcast ? "Start Nowcast" : "Start Forecast"))
                }
                .fireSkyFont(size: 12, weight: .semibold)
                .foregroundStyle(scheme == .dark ? Color(0x14, 0x14, 0x14) : Color.white)
                .frame(maxWidth: .infinity).padding(.vertical, 9)
                .background(FSDesign.accentGradient(dark: scheme == .dark),
                            in: RoundedRectangle(cornerRadius: 8))
                .overlay {
                    if staleHighlight {
                        RoundedRectangle(cornerRadius: 8)
                            .strokeBorder(warm, lineWidth: 1.5)
                    }
                }
            }
            .buttonStyle(.plain)
            .opacity(store.busy || !store.online ? 0.45 : 1)
            .disabled(store.busy || !store.online)
            .help(store.busy
                  ? L10n.tf("当前有任务正在进行（%@），完成或取消后可开始新预测。", store.status)
                  : !store.online ? L10n.t("引擎未连接，请先在右上角重新连接。")
                  : L10n.t("先预检本地数据，确认后开始预测。"))
            .accessibilityHint(startAccessibilityHint)
            if store.busy {
                ProgressView(value: Swift.min(Swift.max(store.percent.isFinite ? store.percent : 0, 0), 100), total: 100)
                HStack {
                    Text(store.status).fireSkyFont(size: 11, relativeTo: .caption)
                        .foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    Spacer()
                    Button { store.cancel() } label: { Image(systemName: "xmark") }
                        .help(L10n.t("取消任务"))
                        .accessibilityLabel(L10n.t("取消任务"))
                }
            }
            if !store.online && !store.error.isEmpty {
                Label(L10n.t("引擎未连接"), systemImage: "exclamationmark.triangle")
                    .fireSkyFont(size: 10, relativeTo: .caption).foregroundStyle(.red)
                Text(store.error).fireSkyFont(size: 11, relativeTo: .caption)
                    .foregroundStyle(.red.opacity(0.9))
                    .fixedSize(horizontal: false, vertical: true)
                    .textSelection(.enabled)
                Button(L10n.t("重新连接")) { Task { await store.connect() } }
                    .buttonStyle(.borderless)
            }
        }
    }

    private var workbenchResults: some View {
        Group {
            if store.page == .nowcast {
                WorkNowcastResultsView()
            } else {
                WorkResultsView()
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
    }
}

struct WorkLocationView: View {
    @EnvironmentObject private var store: Store
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @FocusState private var searchFocused: Bool
    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text(L10n.t(store.page == .regional ? "预测区域" : "观测点"))
                    .fireSkyFont(size: 12.5, weight: .semibold)
                Spacer()
                if store.page != .regional {
                    WorkSegments(options: ["地图", "收藏"], selection: $store.locationTab)
                        .frame(width: dynamicTypeSize.isAccessibilitySize ? 180 : 104)
                    if store.locationTab == "收藏" {
                        Menu {
                            if store.favorites.isEmpty {
                                Text(L10n.t("还没有收藏位置"))
                            } else {
                                ForEach(Array(store.favorites.enumerated()), id: \.offset) { _, item in
                                    Button(role: .destructive) {
                                        store.removeFavorite(item)
                                    } label: {
                                        Label(L10n.text("删除 \(item["name"] as? String ?? "收藏位置")",
                                                        "Remove \(item["name"] as? String ?? "favorite")"), systemImage: "trash")
                                    }
                                }
                            }
                        } label: {
                            Image(systemName: "ellipsis.circle")
                                .font(.system(size: 13))
                                .frame(width: 22, height: 22)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.borderless)
                        .help(L10n.t("管理收藏位置"))
                        .accessibilityLabel(L10n.t("管理收藏位置"))
                    }
                }
            }
            HStack(spacing: 8) {
                TextField(L10n.text("搜索地名（如西湖、杭州）", "Search place (e.g. West Lake)"), text: $store.query).onSubmit { store.search() }
                    .textFieldStyle(.roundedBorder).controlSize(.regular)
                    .font(.system(size: 11))
                    .focused($searchFocused)
                    .onChange(of: store.focusSearchTrigger) { _, _ in
                        if store.page == .point || store.page == .nowcast {
                            searchFocused = true
                        }
                    }
                Button { store.search() } label: {
                    if store.searching { ProgressView().controlSize(.mini).frame(width: 14, height: 14) }
                    else { Image(systemName: "magnifyingglass").frame(width: 14, height: 14) }
                }
                    .help(L10n.t("搜索位置")).accessibilityLabel(L10n.t("搜索位置"))
                    .controlSize(.regular).disabled(store.searching)
                Button { store.locate() } label: {
                    if store.locating { ProgressView().controlSize(.mini).frame(width: 14, height: 14) }
                    else { Image(systemName: "location").frame(width: 14, height: 14) }
                }.help(L10n.t("获取当前位置")).accessibilityLabel(L10n.t("获取当前位置"))
                    .controlSize(.regular).disabled(store.locating)
            }
            if store.page == .regional {
                VStack(spacing: 6) {
                    coordinate(L10n.text("西界", "West"), $store.west)
                    coordinate(L10n.text("东界", "East"), $store.east)
                    coordinate(L10n.text("南界", "South"), $store.south)
                    coordinate(L10n.text("北界", "North"), $store.north)
                    Text("0.25° × 0.25°").foregroundStyle(.secondary).frame(maxWidth: .infinity)
                }
            } else if store.locationTab == "地图" {
                ForecastMap(store: store, mini: true).frame(height: 160)
                    .clipShape(RoundedRectangle(cornerRadius: 6))
            } else {
                // UX #7：收藏可删除（右键菜单），空收藏给出引导而不是空白。
                ScrollView {
                    if store.favorites.isEmpty {
                        VStack(spacing: 6) {
                            Image(systemName: "star").foregroundStyle(.secondary)
                            Text(L10n.t("还没有收藏位置"))
                                .fireSkyFont(size: 11, weight: .medium, relativeTo: .caption)
                            Text(L10n.t("搜索或在地图上选好地点后，点击下方「收藏当前点」。"))
                                .fireSkyFont(size: 11, relativeTo: .caption).foregroundStyle(.secondary)
                                .multilineTextAlignment(.center)
                        }.frame(maxWidth: .infinity, minHeight: 130)
                    } else {
                        VStack(spacing: 6) {
                            ForEach(Array(store.favorites.enumerated()), id: \.offset) { _, item in
                                let favName = item["name"] as? String ?? L10n.text("收藏位置", "Saved spot")
                                let favNote = (item["note"] as? String ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
                                Button {
                                    store.applyLocation(item)
                                } label: {
                                    VStack(alignment: .leading, spacing: 2) {
                                        Text(favName)
                                            .fireSkyFont(size: 12, weight: .medium)
                                        if !favNote.isEmpty {
                                            Text(favNote)
                                                .fireSkyFont(size: 10, relativeTo: .caption)
                                                .foregroundStyle(.secondary)
                                                .lineLimit(1)
                                        }
                                    }
                                    .frame(maxWidth: .infinity, alignment: .leading)
                                }
                                .buttonStyle(.borderless)
                                .contextMenu {
                                    Button(L10n.t("删除收藏"), role: .destructive) { store.removeFavorite(item) }
                                }
                                .help(L10n.t("点击切换到此位置；右键可删除收藏"))
                            }
                        }.padding(6)
                    }
                }.frame(height: 160)
            }
            HStack(spacing: 7) {
                Circle().fill(store.metadataReady ? warm : Color.orange).frame(width: 7, height: 7)
                VStack(alignment: .leading, spacing: 2) {
                    Text(store.name).fireSkyFont(size: 12.5, weight: .semibold)
                    Text(formatLatLon(store.lat, store.lon))
                        .fireSkyFont(size: 10.5, relativeTo: .caption).foregroundStyle(.secondary)
                }
            }
            TextField(L10n.text("机位备注（可选，如：屋顶西南视角）", "Spot note (optional, e.g. rooftop SW view)"), text: $store.spotNote)
                .textFieldStyle(.roundedBorder)
                .controlSize(.regular)
                .font(.system(size: 11))
            let safeElevation = Int((store.elevation.isFinite ? Swift.min(Swift.max(store.elevation, -100_000), 100_000) : 0).rounded())
            Text(store.metadataReady
                 ? L10n.tf("位置已确认 · 海拔 %d m · %@", safeElevation, store.timezone)
                 : L10n.t("位置待确认 · 展开「编辑坐标」获取海拔与时区"))
                .fireSkyFont(size: 10.5, relativeTo: .caption)
                .foregroundStyle(store.metadataReady ? Color.secondary : Color.orange)
                .lineLimit(2)
                .fixedSize(horizontal: false, vertical: true)
                .help(store.metadataReady
                      ? L10n.tf("海拔来源设置：%@；实际来源：%@", store.elevationSourceLabel, store.elevationSourceActualLabel)
                      : L10n.t("确认海拔与时区后才能收藏该点并开始预测。"))
                .accessibilityLabel(store.metadataReady
                                    ? L10n.tf("位置已确认，海拔 %d 米，时区 %@", safeElevation, store.timezone)
                                    : L10n.t("位置待确认，请展开编辑坐标获取海拔与时区"))
            HStack {
                Button(L10n.t("收藏当前点"), systemImage: "star") { store.starLocation() }
                Spacer()
                Button(L10n.t("大地图"), systemImage: "arrow.up.left.and.arrow.down.right") { store.showMapPicker = true }
            }.buttonStyle(.borderless).fireSkyFont(size: 11, relativeTo: .caption)
        }.padding(16).workSurface()
    }
    private func coordinate(_ title: String, _ value: Binding<Double>) -> some View {
        HStack {
            Text(title).foregroundStyle(.secondary)
            Spacer()
            TextField(title, value: value, format: .number.precision(.fractionLength(2)))
                .labelsHidden().frame(width: 110).textFieldStyle(.roundedBorder)
        }
    }
}

struct WorkParametersView: View {
    @EnvironmentObject private var store: Store
    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack {
                Text(L10n.t("观测参数")).fireSkyFont(size: 12.5, weight: .semibold)
                Spacer()
                Button(L10n.t("重置")) { store.chooseDate("今天"); store.phenomenon = "dusk" }
                    .buttonStyle(.borderless).fireSkyFont(size: 11, relativeTo: .caption)
            }
            VStack(alignment: .leading, spacing: 8) {
                Text(L10n.t("目标日期")).fireSkyFont(size: 10.5, relativeTo: .caption).foregroundStyle(.secondary)
                if store.page == .nowcast {
                    WorkSegments(options: ["今天", "明天", "自定义"],
                                 selection: Binding(get: { store.dateTab }, set: { store.chooseDate($0) }),
                                 disabledOptions: ["明天", "自定义"])
                    HStack(alignment: .center, spacing: 6) {
                        Text(L10n.text("实况仅支持距朝/晚霞 4 小时内窗口",
                                       "Nowcast supports only the 4-hour window before dawn/dusk"))
                            .fireSkyFont(size: 10, relativeTo: .caption)
                            .foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                        Spacer(minLength: 4)
                        Button(L10n.text("切到单点", "Point Forecast")) {
                            store.page = .point
                        }
                        .buttonStyle(.borderless)
                        .fireSkyFont(size: 10, weight: .medium, relativeTo: .caption)
                        .foregroundStyle(warm)
                    }
                } else {
                    WorkSegments(options: ["今天", "明天", "自定义"],
                                 selection: Binding(get: { store.dateTab }, set: { store.chooseDate($0) }))
                }
            }
            if store.dateTab == "自定义" && store.page != .nowcast {
                WorkDateButton()
            }
            VStack(alignment: .leading, spacing: 8) {
                Text(L10n.t("观测现象")).fireSkyFont(size: 10.5, relativeTo: .caption).foregroundStyle(.secondary)
                WorkSegments(options: ["dawn", "dusk"], titles: ["朝霞", "晚霞"],
                             selection: $store.phenomenon, accented: true)
            }
            Button(L10n.t("编辑坐标"), systemImage: "slider.horizontal.3") {
                store.editingCoordinates.toggle()
            }
            .buttonStyle(.borderless).fireSkyFont(size: 11, relativeTo: .caption)
            .frame(maxWidth: .infinity).padding(.vertical, 5)
            if store.editingCoordinates {
                VStack(spacing: 10) {
                    TextField(L10n.t("名称"), text: $store.name)
                    number(L10n.t("纬度"), $store.lat)
                    number(L10n.t("经度"), $store.lon)
                    number(L10n.text("海拔 (m)", "Elevation (m)"), $store.elevation)
                    HStack {
                        Text(L10n.t("时区")).foregroundStyle(.secondary)
                        Spacer()
                        Text(store.timezone).monospaced().fireSkyFont(size: 12)
                    }
                    Text(L10n.t("时区按经纬度自动计算"))
                        .fireSkyFont(size: 10.5, relativeTo: .caption).foregroundStyle(.secondary)
                    Button(L10n.t("获取海拔与时区")) { store.lookupMetadata() }
                        .buttonStyle(.borderless).fireSkyFont(size: 11.5)
                    Toggle(L10n.t("已确认海拔与时区"), isOn: $store.metadataReady)
                        .fireSkyFont(size: 11, relativeTo: .caption)
                }.textFieldStyle(.roundedBorder)
            }
            let pageError = store.errorText(for: store.page)
            if !pageError.isEmpty {
                HStack(alignment: .top, spacing: 6) {
                    Text(pageError).font(.system(size: 11)).foregroundStyle(.red)
                        .fixedSize(horizontal: false, vertical: true).textSelection(.enabled)
                    Spacer(minLength: 4)
                    Button { store.clearError() } label: { Image(systemName: "xmark") }
                        .buttonStyle(.borderless).font(.system(size: 10)).foregroundStyle(.secondary)
                        .help(L10n.t("关闭"))
                }
            }
        }.padding(16).workSurface()
    }
    private func number(_ title: String, _ value: Binding<Double>) -> some View {
        HStack {
            Text(title).fireSkyFont(size: 12).foregroundStyle(.secondary)
            Spacer()
            TextField(title, value: value, format: .number).labelsHidden().frame(width: 130)
        }
    }
}

struct WorkDateButton: View {
    @EnvironmentObject private var store: Store
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    var body: some View {
        Button {
            store.calendarMonth = store.date
            store.showDatePicker.toggle()
        } label: {
            HStack(spacing: 8) {
                Image(systemName: "calendar").foregroundStyle(warm)
                Text(store.targetDateLabel).monospacedDigit()
                Spacer(minLength: 4)
                Image(systemName: "chevron.down").font(.system(size: 9, weight: .medium)).foregroundStyle(.secondary)
            }
            .fireSkyFont(size: 12)
            .padding(.horizontal, 11).padding(.vertical, 6).frame(minHeight: 34)
                .background(.quaternary.opacity(0.35), in: RoundedRectangle(cornerRadius: 6))
                .contentShape(Rectangle())
        }.buttonStyle(.plain).help(L10n.t("选择目标日期"))
            .accessibilityLabel(L10n.tf("目标日期 %@", store.targetDateLabel))
            .popover(isPresented: $store.showDatePicker, arrowEdge: .bottom) {
                WorkCalendarView().environment(\.dynamicTypeSize, dynamicTypeSize)
            }
    }
}

private struct WorkCalendarView: View {
    @EnvironmentObject private var store: Store
    @Environment(\.colorScheme) private var scheme
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    private var month: ObservationMonth { ObservationMonth(containing: store.calendarMonth, timezone: store.timezone) }
    private var columns: [GridItem] { Array(repeating: GridItem(.flexible(), spacing: 4), count: 7) }
    private var dayCellSize: CGFloat { dynamicTypeSize.isAccessibilitySize ? 44 : 30 }
    var body: some View {
        VStack(spacing: 12) {
            HStack {
                Text(month.title).fireSkyFont(size: 13, weight: .semibold, relativeTo: .headline)
                Spacer()
                Button { store.calendarMonth = month.moved(-1) } label: {
                    Image(systemName: "chevron.left")
                        .frame(width: dynamicTypeSize.isAccessibilitySize ? 38 : 24,
                               height: dynamicTypeSize.isAccessibilitySize ? 38 : 24)
                }.help(L10n.t("上个月")).accessibilityLabel(L10n.t("上个月"))
                Button { store.calendarMonth = month.moved(1) } label: {
                    Image(systemName: "chevron.right")
                        .frame(width: dynamicTypeSize.isAccessibilitySize ? 38 : 24,
                               height: dynamicTypeSize.isAccessibilitySize ? 38 : 24)
                }.help(L10n.t("下个月")).accessibilityLabel(L10n.t("下个月"))
            }.buttonStyle(.plain)
            LazyVGrid(columns: columns, spacing: 4) {
                ForEach(month.weekdaySymbols, id: \.self) { day in
                    Text(day).fireSkyFont(size: 10, relativeTo: .caption)
                        .foregroundStyle(.secondary)
                        .frame(maxWidth: .infinity, minHeight: dynamicTypeSize.isAccessibilitySize ? 38 : 22)
                }
                ForEach(month.days, id: \.self) { day in
                    let selected = month.calendar.isDate(day, inSameDayAs: store.date)
                    let current = month.calendar.isDate(day, equalTo: month.start, toGranularity: .month)
                    let today = month.calendar.isDate(day, inSameDayAs: .now)
                    Button { select(day) } label: {
                        Text("\(month.calendar.component(.day, from: day))")
                            .fireSkyFont(size: 11, weight: selected ? .semibold : .regular, relativeTo: .caption)
                            .monospacedDigit()
                            .foregroundStyle(selected ? (scheme == .dark ? Color.black : Color.white)
                                             : current ? Color.primary : Color.secondary.opacity(0.55))
                            .frame(maxWidth: .infinity).frame(height: dayCellSize)
                            .background(selected ? warm : .clear, in: Circle())
                            .overlay { Circle().stroke(today && !selected ? warm.opacity(0.7) : .clear, lineWidth: 1) }
                            .contentShape(Circle())
                    }.buttonStyle(.plain).accessibilityLabel(ObservationDate.label(day, timezone: store.timezone))
                        .accessibilityAddTraits(selected ? .isSelected : [])
                }
            }
            Divider()
            HStack {
                Button(L10n.t("今天")) { select(.now) }.buttonStyle(.plain).foregroundStyle(warm)
                Spacer()
                Button { store.showDatePicker = false } label: {
                    Image(systemName: "xmark").frame(width: 24, height: 24)
                }.buttonStyle(.plain).help(L10n.t("关闭日历"))
                    .accessibilityLabel(L10n.t("关闭日历")).keyboardShortcut(.cancelAction)
            }.fireSkyFont(size: 11, relativeTo: .caption)
        }.padding(14).frame(width: dynamicTypeSize.isAccessibilitySize ? 380 : 262)
            .tint(warm).fireSkySurface(role: .overlay, cornerRadius: 10)
    }
    private func select(_ day: Date) {
        store.date = day
        store.showDatePicker = false
    }
}

/// UX #3：参数变更后旧结果保留，用此徽标说明结果对应旧参数，并提供一键重算。
struct WorkStaleResultBanner: View {
    @EnvironmentObject private var store: Store
    var body: some View {
        if store.resultParametersStale {
            HStack(spacing: 8) {
                Image(systemName: "exclamationmark.arrow.triangle.2.circlepath")
                    .foregroundStyle(.orange)
                Text(L10n.t("参数已变更 · 当前结果对应旧参数"))
                    .font(.system(size: 10, weight: .medium)).foregroundStyle(.orange)
                    .help(store.resultParamsSummary)
                Spacer(minLength: 4)
                Button(L10n.t("按新参数重算")) { store.beginCheck() }
                    .buttonStyle(.borderless).font(.system(size: 10))
                    .disabled(store.busy || !store.online)
                    .help(store.busy ? L10n.text("当前有任务正在进行，完成或取消后可重算。", "A task is running; finish or cancel it before recomputing.") : store.resultParamsSummary)
            }
            .padding(.horizontal, 10).padding(.vertical, 6)
            .background(Color.orange.opacity(0.10), in: RoundedRectangle(cornerRadius: 6))
            .help(store.resultParamsSummary)
        }
    }
}

struct WorkAnalysisTabs: View {
    @EnvironmentObject private var store: Store
    @Environment(\.colorScheme) private var scheme
    @Environment(\.colorSchemeContrast) private var contrast
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Namespace private var tabIndicator

    private var useGlass: Bool { !reduceTransparency && contrast != .increased }

    var body: some View {
        HStack(spacing: 3) {
            ForEach(["概览", "大气剖面", "逐时台账"], id: \.self) { tab in
                let selected = store.resultTab == tab
                Button {
                    withAnimation(reduceMotion ? nil : .easeInOut(duration: 0.18)) { store.resultTab = tab }
                } label: {
                    Text(L10n.t(tab))
                        .fireSkyFont(size: 11.5, weight: selected ? .semibold : .regular)
                        .foregroundStyle(selected ? Color.primary : Color.secondary)
                        .padding(.horizontal, 13).padding(.vertical, 5.5)
                        .background {
                            if selected {
                                Capsule()
                                    .fill(scheme == .dark ? Color.white.opacity(0.16) : Color.white.opacity(0.94))
                                    .shadow(color: scheme == .dark ? Color.black.opacity(0.20) : Color(0x1E, 0x2B, 0x42).opacity(0.055),
                                            radius: 1.5, y: 0.75)
                                    .overlay {
                                        Capsule().strokeBorder(
                                            scheme == .dark ? Color.white.opacity(0.18) : Color.black.opacity(0.06),
                                            lineWidth: 0.5
                                        )
                                    }
                                    .matchedGeometryEffect(id: "active-tab-pill", in: tabIndicator)
                            }
                        }
                        .contentShape(Capsule())
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(selected ? .isSelected : [])
            }
        }
        .padding(3)
        .background {
            if useGlass {
                #if compiler(>=6.2)
                if #available(macOS 26.0, *) {
                    Color.clear.glassEffect(.regular, in: .capsule)
                } else {
                    Capsule().fill(.ultraThinMaterial)
                }
                #else
                Capsule().fill(.ultraThinMaterial)
                #endif
            } else {
                Capsule().fill(scheme == .dark ? Color(0x16, 0x1E, 0x2E) : Color(0xEA, 0xF0, 0xF6))
            }
        }
        .overlay {
            Capsule().strokeBorder(
                scheme == .dark ? Color.white.opacity(0.10) : Color.black.opacity(0.06),
                lineWidth: 0.5
            )
        }
    }
}

struct WorkAODValue: View {
    let summary: AODSummary
    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(summary.source).font(.system(size: 9.5, weight: .medium)).foregroundStyle(coolAccent)
            Text(summary.value).font(.system(size: 16, weight: .semibold)).monospacedDigit()
                .foregroundStyle(summary.available ? Color.primary : Color.secondary)
                .lineLimit(1).minimumScaleFactor(0.8)
        }.frame(maxWidth: .infinity, alignment: .leading).help(summary.detail)
    }
}

struct WorkSharedDiagnosis: View {
    let report: JSONObject

    var body: some View {
        if let evolution = report["cloud_evolution"] as? JSONObject {
            WorkDiagnosticGroup(title: L10n.text("云体演化", "Cloud Evolution")) {
                diagnosticRow(L10n.text("趋势", "Trend"), evolution["trend"])
                diagnosticRow(L10n.text("目标分数变化", "Target score delta"), evolution["target_score_change"], digits: 3)
                diagnosticRow(L10n.text("云隙闭合风险", "Gap closure risk"), evolution["cloud_hole_closure_risk"], percentValue: true)
                diagnosticRow(L10n.text("比较起点", "Comparison start"), evolution["comparison_start_local"])
                diagnosticRow(L10n.text("比较终点", "Comparison end"), evolution["comparison_end_local"])
            }
        }
        if let color = report["color_diagnosis"] as? JSONObject, !color.isEmpty {
            WorkDiagnosticGroup(title: L10n.text("色彩诊断", "Color Diagnosis")) {
                diagnosticRow(L10n.text("色彩类型", "Color type"), color["type"])
                diagnosticRow(L10n.text("诊断支持度", "Confidence"), color["confidence"], percentValue: true)
                diagnosticRow(L10n.text("云相", "Cloud phase"), color["cloud_phase"])
                diagnosticRow(L10n.text("诊断来源", "Diagnosis source"), color["source"])
            }
        }
        if let roles = report["source_roles"] as? JSONObject {
            WorkDiagnosticGroup(title: L10n.text("数据角色", "Data Roles")) {
                diagnosticRow(L10n.text("主要来源", "Primary source"), roles["primary"])
                diagnosticRow(L10n.text("辅助来源", "Auxiliary source"), roles["auxiliary"])
                if let provenance = report["data_provenance"] as? JSONObject {
                    diagnosticRow(L10n.text("本次使用观测", "Observation used"), provenance["observation_used"])
                }
            }
        }
    }
}

struct WorkDiagnosticGroup<Content: View>: View {
    let title: String
    @ViewBuilder let content: () -> Content

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(title).font(.system(size: 11, weight: .semibold)).foregroundStyle(.secondary)
            VStack(alignment: .leading, spacing: 6, content: content)
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(.quaternary.opacity(0.18), in: RoundedRectangle(cornerRadius: 6))
    }
}

func diagnosticRow(_ title: String, _ value: Any?, digits: Int = 2,
                          suffix: String = "", percentValue: Bool = false) -> some View {
    HStack(alignment: .firstTextBaseline, spacing: 10) {
        Text(title).foregroundStyle(.secondary)
        Spacer(minLength: 10)
        Text(diagnosticValue(value, digits: digits, suffix: suffix, percentValue: percentValue))
            .multilineTextAlignment(.trailing)
            .textSelection(.enabled)
            .lineLimit(2)
    }.font(.system(size: 10))
}

private struct WorkSurface: ViewModifier {
    var emphasized = false
    func body(content: Content) -> some View {
        // 内容表面退出通用玻璃：正文、指标和图表保持稳定底色与清晰边界。
        content.fireSkySurface(role: .content, emphasized: emphasized)
    }
}

struct WorkSegments: View {
    let options: [String]
    var titles: [String]? = nil
    @Binding var selection: String
    var accented = false
    var disabledOptions: Set<String> = []
    @Environment(\.colorScheme) private var scheme
    @Environment(\.colorSchemeContrast) private var contrast
    var body: some View {
        HStack(spacing: 2) {
            ForEach(Array(options.enumerated()), id: \.element) { index, value in
                let selected = selection == value
                let isDisabled = disabledOptions.contains(value)
                let label = titles?[index] ?? value
                Button { selection = value } label: {
                    Text(L10n.t(label))
                        .fireSkyFont(size: 11, weight: selected ? .semibold : .regular,
                                     relativeTo: .caption)
                        .foregroundStyle(selected && accented
                                          ? (scheme == .dark ? warm : Color(0xB3, 0x3F, 0x23))
                                          : selected ? Color.primary : Color.secondary)
                        .multilineTextAlignment(.center)
                        .fixedSize(horizontal: false, vertical: true)
                        .frame(maxWidth: .infinity).padding(.vertical, 5)
                        .frame(minHeight: 26)
                        .background {
                            if selected {
                                RoundedRectangle(cornerRadius: 6)
                                    .fill(accented
                                          ? warm.opacity(scheme == .dark ? 0.20 : 0.13)
                                          : scheme == .dark ? Color.white.opacity(0.16) : Color.white.opacity(0.95))
                                    .shadow(color: accented
                                            ? Color.clear
                                            : (scheme == .dark ? Color.black.opacity(0.20) : Color(0x1E, 0x2B, 0x42).opacity(0.055)),
                                            radius: 1.5, y: 0.75)
                            }
                        }
                        .overlay {
                            if selected && (accented || contrast == .increased) {
                                RoundedRectangle(cornerRadius: 6)
                                    .strokeBorder(
                                        accented ? warm.opacity(0.32) : Color.primary.opacity(0.35),
                                        lineWidth: 0.75
                                    )
                            }
                        }
                        .contentShape(Rectangle())
                }.buttonStyle(.plain)
                    .disabled(isDisabled)
                    .opacity(isDisabled ? 0.42 : 1)
                    .accessibilityLabel(L10n.text(
                        "\(label)\(selected ? "，已选中" : "")",
                        "\(L10n.t(label))\(selected ? ", selected" : "")"
                    ))
                    .accessibilityAddTraits(selected ? .isSelected : [])
            }
        }.padding(3)
            .background(Color.primary.opacity(scheme == .dark ? 0.075 : 0.05), in: RoundedRectangle(cornerRadius: 8))
            .overlay {
                RoundedRectangle(cornerRadius: 8)
                    .strokeBorder(Color.primary.opacity(contrast == .increased ? 0.35 : 0.07),
                                  lineWidth: contrast == .increased ? 1 : 0.5)
            }
    }
}

extension View {
    func workSurface(emphasized: Bool = false) -> some View { modifier(WorkSurface(emphasized: emphasized)) }
    func workChip() -> some View {
        padding(.horizontal, 6).padding(.vertical, 2)
            .background(.quaternary.opacity(0.45), in: RoundedRectangle(cornerRadius: 5))
            .overlay { RoundedRectangle(cornerRadius: 5).stroke(.secondary.opacity(0.22), lineWidth: 1) }
    }
}

func format(_ value: Any?, digits: Int = 2) -> String {
    guard let raw = number(value) else { return "—" }
    let safeDigits = Swift.min(Swift.max(digits, 0), 12)
    let clean = abs(raw) < 0.5 * pow(10.0, -Double(safeDigits)) ? 0.0 : raw
    return String(format: "%.*f", safeDigits, clean)
}

func number(_ value: Any?) -> Double? {
    guard let number = value as? NSNumber,
          CFGetTypeID(number) != CFBooleanGetTypeID(),
          number.doubleValue.isFinite else { return nil }
    return number.doubleValue
}

func strictBool(_ value: Any?) -> Bool? {
    guard let number = value as? NSNumber,
          CFGetTypeID(number) == CFBooleanGetTypeID() else { return nil }
    return number.boolValue
}

func safeInt(_ value: Any?, min minVal: Int = Int.min / 2, max maxVal: Int = Int.max / 2) -> Int? {
    guard let raw = number(value) else { return nil }
    let rounded = raw.rounded()
    guard abs(raw - rounded) < 1e-6,
          rounded >= Double(minVal),
          rounded <= Double(maxVal) else { return nil }
    return Int(rounded)
}

func safeInt64(_ value: Any?, min minVal: Int64 = 0, max maxVal: Int64 = Int64.max / 2) -> Int64? {
    guard let raw = number(value) else { return nil }
    let rounded = raw.rounded()
    guard abs(raw - rounded) < 1e-3,
          rounded >= Double(minVal),
          rounded <= Double(maxVal) else { return nil }
    return Int64(rounded)
}

/// Safely opens an existing non-symlink directory in Finder (never launching executable files or `.app` bundles).
func openVerifiedDirectory(path: String) {
    let trimmed = path.trimmingCharacters(in: .whitespacesAndNewlines)
    guard !trimmed.isEmpty else { return }
    let url = URL(fileURLWithPath: trimmed, isDirectory: true).standardizedFileURL
    guard url.pathExtension.lowercased() != "app" else { return }
    guard let attrs = try? FileManager.default.attributesOfItem(atPath: url.path),
          (attrs[.type] as? FileAttributeType) == .typeDirectory else { return }
    NSWorkspace.shared.open(url)
}

func diagnosticValue(_ value: Any?, digits: Int = 2, suffix: String = "",
                             percentValue: Bool = false) -> String {
    ReportDiagnosticValue.text(value, digits: digits, suffix: suffix, percent: percentValue) { sceneLabel($0) }
}

func sceneLabel(_ value: Any?) -> String {
    guard let value = value as? String, !value.isEmpty else { return "—" }
    switch value {
    case "clear": return L10n.text("晴空", "Clear sky")
    case "forward_cloud_field": return L10n.text("前向云场", "Forward cloud field")
    case "burnable_cloud_field": return L10n.text("可烧云场", "Burnable cloud field")
    case "solar_incoming_blocked_field": return L10n.text("入射受阻", "Solar path blocked")
    case "local_deck": return L10n.text("近场云层", "Local cloud deck")
    case "distant_target": return L10n.text("远场目标", "Distant target")
    case "remote_boundary": return L10n.text("远端边界", "Remote boundary")
    case "cloud_hole": return L10n.text("云隙", "Cloud gap")
    case "convective_risk": return L10n.text("对流风险", "Convective risk")
    case "invalid": return L10n.text("缺测", "Missing")
    case "unknown": return L10n.text("未知", "Unknown")
    case "forming": return L10n.text("形成中", "Forming")
    case "strengthening": return L10n.text("增强", "Strengthening")
    case "dissipating": return L10n.text("消散中", "Dissipating")
    case "weakening": return L10n.text("减弱", "Weakening")
    case "steady": return L10n.text("稳定", "Steady")
    case "golden": return L10n.text("金黄", "Golden")
    case "orange_red": return L10n.text("橙红", "Orange-red")
    case "deep_red": return L10n.text("深红", "Deep red")
    case "muted_glow": return L10n.text("暗淡霞光", "Muted glow")
    case "water": return L10n.text("水云", "Liquid cloud")
    case "ice": return L10n.text("冰云", "Ice cloud")
    case "mixed": return L10n.text("混合相", "Mixed phase")
    case "numerical_model": return L10n.text("数值模式", "Numerical model")
    case "satellite_observation": return L10n.text("卫星观测", "Satellite observation")
    default: return value.replacingOccurrences(of: "_", with: " ")
    }
}

func modelColor(_ model: String) -> Color { model == "ec" ? coolAccent : warm }

func extractClockHHMM(_ value: String?) -> String? {
    guard let raw = value?.trimmingCharacters(in: .whitespacesAndNewlines),
          raw.count >= 16 else { return nil }
    let bytes = Array(raw.utf8)
    guard bytes.count >= 16,
          bytes[4] == 0x2D, bytes[7] == 0x2D,
          (bytes[10] == 0x54 || bytes[10] == 0x20),
          bytes[13] == 0x3A else { return nil }
    let digitIdx = [0, 1, 2, 3, 5, 6, 8, 9, 11, 12, 14, 15]
    guard digitIdx.allSatisfy({ bytes[$0] >= 0x30 && bytes[$0] <= 0x39 }) else { return nil }
    return String(raw.dropFirst(11).prefix(5))
}

func timeLabel(_ value: String?) -> String {
    extractClockHHMM(value) ?? "—"
}

func windowLabel(_ report: JSONObject?) -> String {
    guard let value = report?["timing_window"] as? JSONObject else { return "—" }
    return "\(timeLabel(value["start_time_local"] as? String)) – \(timeLabel(value["end_time_local"] as? String))"
}

func percent(_ value: Any?) -> String {
    guard let raw = number(value) else { return "—" }
    let clean = abs(raw * 100) < 0.5 ? 0.0 : raw * 100
    return String(format: "%.0f%%", clean)
}

func familyLabel(_ value: Any?) -> String {
    switch value as? String {
    case "high": return L10n.t("高云压力族")
    case "middle": return L10n.t("中云压力族")
    case "low": return L10n.t("低云压力族")
    default: return L10n.t("无可烧目标云")
    }
}

func genusLabel(_ value: String) -> String {
    switch value {
    case "cirrus": return L10n.text("卷云", "Cirrus")
    case "cirrocumulus": return L10n.text("卷积云", "Cirrocumulus")
    case "cirrostratus": return L10n.text("卷层云", "Cirrostratus")
    case "altocumulus": return L10n.text("高积云", "Altocumulus")
    case "altostratus": return L10n.text("高层云", "Altostratus")
    case "nimbostratus": return L10n.text("雨层云", "Nimbostratus")
    case "stratocumulus": return L10n.text("层积云", "Stratocumulus")
    case "stratus": return L10n.text("层云", "Stratus")
    case "cumulus": return L10n.text("积云", "Cumulus")
    case "cumulonimbus": return L10n.text("积雨云", "Cumulonimbus")
    default: return value.replacingOccurrences(of: "_", with: " ")
    }
}

/// Percent text for 0–1 ratio fields; missing values show the missing mark, never 0%.
func ratioText(_ value: Any?) -> String {
    guard let raw = number(value) else { return "—" }
    let clean = abs(raw * 100) < 0.5 ? 0.0 : raw * 100
    return String(format: "%.0f%%", clean)
}

func ratioSeriesColor(_ kind: String) -> Color {
    switch kind {
    case "coverage": return coverageColor
    case "ratio": return illuminationColor
    default: return transmissionColor
    }
}

func ratioSeriesLabel(_ kind: String) -> String {
    switch kind {
    case "coverage": return L10n.text("可烧云占比", "Burnable coverage")
    case "ratio": return L10n.text("可烧比例", "Burnable ratio")
    default: return L10n.text("气溶胶回程 T", "Aerosol return T")
    }
}
