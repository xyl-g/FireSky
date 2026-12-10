import SwiftUI

private let SettingsCategories = ["通用", "数据", "高级"]

/// 设置页（对齐 macOS v1.9.10 SettingsView：胶囊分类切换 + 运行状态摘要 + 图标行分组卡 + 保留清理 + 后台同步 + 作用域错误）。
struct SettingsView: View {
    @EnvironmentObject private var store: Store
    @Environment(\.colorScheme) private var scheme
    @Environment(\.horizontalSizeClass) private var sizeClass
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Namespace private var categoryIndicator

    var body: some View {
        NavigationStack {
            VStack(spacing: 0) {
                categoryBar
                    .padding(.horizontal, 16)
                    .padding(.top, 8)
                    .padding(.bottom, 10)

                ScrollViewReader { proxy in
                    ScrollView {
                        VStack(alignment: .leading, spacing: 18) {
                            if store.settingsCategory == "通用" {
                                generalSection(scrollProxy: proxy)
                            } else if store.settingsCategory == "数据" {
                                dataSection(scrollProxy: proxy)
                            } else {
                                advancedSection
                            }
                        }
                        .padding(.horizontal, 16)
                        .padding(.top, 6)
                        .padding(.bottom, 28)
                    }
                }
            }
            .workPageBackground()
            .navigationTitle(L10n.navSettings)
        }
    }

    // MARK: - 顶部胶囊分类栏

    private var categoryBar: some View {
        HStack(spacing: 4) {
            ForEach(SettingsCategories, id: \.self) { item in
                let selected = store.settingsCategory == item
                Button {
                    withAnimation(reduceMotion ? nil : .easeInOut(duration: 0.18)) {
                        store.settingsCategory = item
                    }
                } label: {
                    HStack(spacing: 6) {
                        Image(systemName: categorySymbol(item))
                            .fireSkyFont(size: 13, weight: selected ? .semibold : .regular, relativeTo: .subheadline)
                        Text(categoryTitle(item))
                            .font(.subheadline.weight(selected ? .semibold : .regular))
                    }
                    .frame(maxWidth: .infinity, minHeight: 44)
                    .foregroundStyle(selected ? Color.primary : Color.secondary)
                    .background {
                        if selected {
                            Capsule()
                                .fill(scheme == .dark ? Color.white.opacity(0.11) : Color.white.opacity(0.95))
                                .matchedGeometryEffect(id: "ios-settings-cat-pill", in: categoryIndicator)
                        }
                    }
                    .overlay(alignment: .bottom) {
                        if selected {
                            Capsule().fill(warm).frame(width: 22, height: 2.5)
                                .offset(y: -2)
                                .matchedGeometryEffect(id: "ios-settings-cat-line", in: categoryIndicator)
                        }
                    }
                    .contentShape(Capsule())
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(selected ? .isSelected : [])
            }
        }
        .padding(4)
        .background(
            Capsule().fill(scheme == .dark ? Color(0x16, 0x1E, 0x2E) : Color(0xEA, 0xF0, 0xF6))
        )
        .overlay {
            Capsule().strokeBorder(FSDesign.surfaceBorder(role: .grouped, dark: scheme == .dark, emphasized: false), lineWidth: 1)
        }
    }

    // MARK: - 通用

    private func generalSection(scrollProxy: ScrollViewProxy) -> some View {
        VStack(alignment: .leading, spacing: 18) {
            runtimeSummaryCard(scrollProxy: scrollProxy)

            VStack(alignment: .leading, spacing: 8) {
                sectionLabel(L10n.text("界面", "Interface"))
                VStack(spacing: 0) {
                    VStack(alignment: .leading, spacing: 10) {
                        HStack(spacing: 12) {
                            iconBadge("paintpalette")
                            VStack(alignment: .leading, spacing: 2) {
                                Text(L10n.text("外观", "Appearance")).font(.subheadline.weight(.medium))
                                Text(appearanceSubtitle).font(.caption).foregroundStyle(.secondary)
                            }
                            Spacer()
                        }
                        Picker(L10n.t("主题"), selection: $store.appearance) {
                            Text(L10n.t("跟随系统")).tag("system")
                            Text(L10n.t("浅色")).tag("light")
                            Text(L10n.t("深色")).tag("dark")
                        }
                        .pickerStyle(.segmented)
                        .onChange(of: store.appearance) { _ in store.saveAppearance() }
                        .accessibilityIdentifier("appearance-picker")
                    }
                    .padding(.vertical, 12)

                    Divider().opacity(0.55).padding(.leading, 46)

                    VStack(alignment: .leading, spacing: 10) {
                        HStack(spacing: 12) {
                            iconBadge("globe")
                            VStack(alignment: .leading, spacing: 2) {
                                Text(L10n.text("语言", "Language")).font(.subheadline.weight(.medium))
                                Text(store.appLanguage.label).font(.caption).foregroundStyle(.secondary)
                            }
                            Spacer()
                        }
                        Picker(L10n.text("界面语言", "Interface language"), selection: $store.appLanguage) {
                            Text(L10n.text("跟随系统", "System")).tag(L10n.Language.system)
                            Text("中文").tag(L10n.Language.chinese)
                            Text("English").tag(L10n.Language.english)
                        }
                        .pickerStyle(.segmented)
                    }
                    .padding(.vertical, 12)
                }
                .padding(.horizontal, 16)
                .fireSkySurface(role: .content, cornerRadius: 14)
            }

            remoteServerCard
                .id("anchor-server")
        }
    }

    private func runtimeSummaryCard(scrollProxy: ScrollViewProxy) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text(L10n.text("运行状态摘要", "Runtime Summary")).font(.subheadline.weight(.semibold))
                Spacer()
                Button {
                    withAnimation(reduceMotion ? nil : .easeInOut(duration: 0.18)) {
                        store.settingsCategory = "数据"
                    }
                } label: {
                    Label(L10n.text("查看服务端状态", "View server status"),
                          systemImage: "arrow.right.circle")
                        .font(.caption.weight(.medium))
                        .frame(minHeight: 44)
                }
                .buttonStyle(.borderless)
            }
            LazyVGrid(columns: [GridItem(.flexible(), spacing: 10), GridItem(.flexible(), spacing: 10)], spacing: 10) {
                Button {
                    if reduceMotion {
                        scrollProxy.scrollTo("anchor-server", anchor: .top)
                    } else {
                        withAnimation { scrollProxy.scrollTo("anchor-server", anchor: .top) }
                    }
                } label: {
                    statusBadge(
                        title: L10n.text("服务器连接", "Server"),
                        value: store.online
                            ? L10n.text("已连接", "Connected")
                            : store.hasSavedRemoteServer
                                ? L10n.text("未连接", "Offline")
                                : L10n.text("未配置", "Not configured"),
                        healthy: store.online,
                        showChevron: true
                    )
                }
                .buttonStyle(.plain)
                statusBadge(title: L10n.text("数据源与同步", "Data & Sync"),
                            value: store.dataSyncConfigured ? L10n.text("已配置", "Configured") : L10n.text("按需准备", "On-demand"),
                            healthy: store.dataSyncConfigured || store.camsConfigured || store.usesGeosFP)
                statusBadge(title: store.usesGeosFP ? "GEOS-FP" : "CAMS ADS",
                            value: store.usesGeosFP
                                ? L10n.text("免密钥直连", "No-key HTTPS")
                                : (store.camsConfigured ? L10n.text("已配置", "Configured") : L10n.t("未配置")),
                            healthy: store.usesGeosFP || store.camsConfigured)
                statusBadge(title: L10n.text("保留策略", "Retention"),
                            value: store.retentionConfigured ? L10n.text("已启用", "Active") : L10n.t("不限制"),
                            healthy: store.retentionConfigured)
            }
        }
        .padding(16)
        .fireSkySurface(role: .content, cornerRadius: 14)
    }

    private func statusBadge(title: String, value: String, healthy: Bool, showChevron: Bool = false) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 4) {
                Text(title).font(.caption2).foregroundStyle(.secondary)
                if showChevron {
                    Spacer(minLength: 0)
                    Image(systemName: "chevron.right")
                        .fireSkyFont(size: 11, weight: .semibold, relativeTo: .caption2)
                        .foregroundStyle(.tertiary)
                }
            }
            HStack(spacing: 6) {
                Circle().fill(healthy ? fsSuccess : fsWarning).frame(width: 6, height: 6)
                Text(value).font(.caption.weight(.semibold)).lineLimit(1)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 12).padding(.vertical, 10)
        .background(Color.primary.opacity(scheme == .dark ? 0.045 : 0.03),
                    in: RoundedRectangle(cornerRadius: 10))
        .overlay {
            RoundedRectangle(cornerRadius: 10)
                .strokeBorder(Color.secondary.opacity(0.14), lineWidth: 1)
        }
    }

    // MARK: - 数据

    private let dataAnchors: [(String, String)] = [
        ("CAMS", "anchor-cams"), ("连通性", "anchor-probe"),
        ("同步", "anchor-sync"), ("存储与保留", "anchor-retention"),
        ("海拔", "anchor-elevation"),
    ]

    private func dataSection(scrollProxy: ScrollViewProxy) -> some View {
        VStack(alignment: .leading, spacing: 16) {
            Label(
                L10n.text(
                    "只读状态：CAMS Key、后台同步策略与存储保留规则请在桌面端配置。",
                    "Read-only status: configure CAMS key, background sync, and retention rules on desktop."
                ),
                systemImage: "lock.shield"
            )
            .font(.caption.weight(.medium))
            .foregroundStyle(.secondary)
            .padding(12)
            .frame(maxWidth: .infinity, alignment: .leading)
            .fireSkySurface(role: .grouped, cornerRadius: 12)

            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 8) {
                    ForEach(dataAnchors, id: \.1) { anchor in
                        Button {
                            if reduceMotion {
                                scrollProxy.scrollTo(anchor.1, anchor: .top)
                            } else {
                                withAnimation { scrollProxy.scrollTo(anchor.1, anchor: .top) }
                            }
                        } label: {
                            Text(L10n.t(anchor.0))
                                .font(.caption.weight(.medium))
                                .padding(.horizontal, 12).padding(.vertical, 8)
                                .frame(minHeight: 44)
                                .background(Color.primary.opacity(scheme == .dark ? 0.06 : 0.045),
                                            in: Capsule())
                                .overlay {
                                    Capsule().strokeBorder(Color.secondary.opacity(0.16), lineWidth: 1)
                                }
                        }
                        .buttonStyle(.plain)
                        .foregroundStyle(.secondary)
                    }
                }
            }

            camsBlock
                .padding(16)
                .fireSkySurface(role: .content, cornerRadius: 14)
                .id("anchor-cams")

            DownloadProbeView()
                .id("anchor-probe")

            dataSyncBlock
                .padding(16)
                .fireSkySurface(role: .content, cornerRadius: 14)
                .id("anchor-sync")

            retentionBlock
                .padding(16)
                .fireSkySurface(role: .content, cornerRadius: 14)
                .id("anchor-retention")

            aerosolSourceBlock
                .padding(16)
                .fireSkySurface(role: .content, cornerRadius: 14)

            elevationSourceBlock
                .padding(16)
                .fireSkySurface(role: .content, cornerRadius: 14)
                .id("anchor-elevation")
        }
    }

    private var camsBlock: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("CAMS · Copernicus ADS").font(.headline)
            HStack(alignment: .top, spacing: 10) {
                Image(systemName: store.camsConfigured ? "checkmark.circle.fill" : "key")
                    .foregroundStyle(store.camsConfigured ? fsSuccess : Color.secondary)
                Text(store.camsConfigurationDescription).font(.callout).fixedSize(horizontal: false, vertical: true)
                Spacer()
                Button { Task { await store.refreshCAMSConfiguration() } } label: {
                    Image(systemName: "arrow.clockwise")
                        .frame(minWidth: 44, minHeight: 44)
                        .contentShape(Rectangle())
                }.buttonStyle(.borderless)
                    .disabled(!store.online)
                    .accessibilityLabel(L10n.refresh)
            }
            Text(L10n.text(
                "服务端状态只读；如需配置或更换 ADS Personal Access Token，请在桌面端修改。",
                "Server status is read-only; configure or update the ADS Personal Access Token on desktop."
            ))
            .font(.caption).foregroundStyle(.secondary)
            .fixedSize(horizontal: false, vertical: true)
        }
    }

    private var anySyncInProgress: Bool {
        if store.dataSyncRunning { return true }
        for name in ["cams", "gfs", "ec"] {
            let state = store.dataSyncState[name] as? JSONObject ?? [:]
            let result = state["last_result"] as? JSONObject ?? [:]
            if (state["in_progress"] as? Bool ?? false) || (result["status"] as? String) == "in_progress" {
                return true
            }
        }
        return false
    }

    private var dataSyncBlock: some View {
        let interval = store.dataSyncInterval.trimmingCharacters(in: .whitespacesAndNewlines)
        let horizon = store.dataSyncLeadHorizon.trimmingCharacters(in: .whitespacesAndNewlines)
        let anchorLabel = store.regionDefinitions.first(where: { ($0["code"] as? String ?? "") == store.dataSyncAnchor })?["label"] as? String
        let enabledSources = [
            store.dataSyncCAMS ? "CAMS" : nil,
            store.dataSyncGFS ? "GFS" : nil,
            store.dataSyncEC ? "EC" : nil,
        ].compactMap { $0 }

        return VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 8) {
                Text(L10n.t("后台同步")).font(.headline)
                Spacer()
                Text(store.dataSyncEnabled
                     ? L10n.text("已启用", "Enabled")
                     : L10n.text("未启用", "Disabled"))
                    .font(.caption2.weight(.medium))
                    .foregroundStyle(store.dataSyncEnabled ? fsSuccess : Color.secondary)
                    .padding(.horizontal, 8).padding(.vertical, 3)
                    .background((store.dataSyncEnabled ? fsSuccess : Color.secondary).opacity(0.12), in: Capsule())
                Button {
                    Task { await store.loadDataSyncSettings() }
                } label: {
                    Image(systemName: "arrow.clockwise")
                        .frame(minWidth: 44, minHeight: 44)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.borderless)
                .disabled(!store.online)
                .accessibilityLabel(L10n.text("刷新同步状态", "Refresh sync status"))
            }
            let summaryColumns = Array(repeating: GridItem(.flexible(), spacing: 10), count: sizeClass == .compact ? 2 : 3)
            LazyVGrid(columns: summaryColumns, spacing: 10) {
                readOnlyStatTile(L10n.text("启用数据源", "Sources"),
                                 value: enabledSources.isEmpty ? L10n.t("未设置") : enabledSources.joined(separator: " / "))
                readOnlyStatTile(L10n.t("同步间隔"),
                                 value: interval.isEmpty ? L10n.t("未设置") : "\(interval) \(L10n.t("分钟"))")
                readOnlyStatTile(L10n.t("GFS/EC 时效上限"),
                                 value: horizon.isEmpty ? L10n.t("未设置") : "\(horizon) \(L10n.t("小时"))")
                if let anchorLabel, !anchorLabel.isEmpty {
                    readOnlyStatTile(L10n.t("锚定区域"), value: anchorLabel)
                }
            }
            if store.dataSyncLoaded {
                Divider().opacity(0.4)
                VStack(alignment: .leading, spacing: 6) {
                    Text(L10n.t("同步状态")).font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                    syncSourceRow("cams", store.usesGeosFP ? "GEOS-FP" : "CAMS")
                    syncSourceRow("gfs", "GFS")
                    syncSourceRow("ec", "EC")
                }
            }
        }
        .task(id: anySyncInProgress) {
            guard anySyncInProgress else { return }
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(3))
                guard !Task.isCancelled else { break }
                await store.refreshDataSyncState()
            }
        }
    }

    private func syncSourceRow(_ name: String, _ label: String) -> some View {
        let state = store.dataSyncState[name] as? JSONObject ?? [:]
        let result = state["last_result"] as? JSONObject ?? [:]
        let status = result["status"] as? String ?? ""
        let cycle = state["last_cycle"] as? String ?? ""
        let failures = (state["consecutive_failures"] as? NSNumber)?.intValue ?? 0
        let suspended = state["suspended"] as? Bool ?? false
        let inProgress = (state["in_progress"] as? Bool ?? false)
            || status == "in_progress"
            || (store.dataSyncRunning && store.dataSyncActiveSource == name)
        let live = (store.dataSyncRunning && store.dataSyncActiveSource == name)
            ? (store.dataSyncProgress[name] as? JSONObject)
            : (inProgress ? (state["live_progress"] as? JSONObject) : nil)
        let livePercent = (live?["percent"] as? NSNumber)?.doubleValue
        let liveMessage = live?["message"] as? String ?? ""
        let nextRetry = state["next_retry_at_utc"] as? String ?? ""
        let badge: String
        let color: Color
        if inProgress {
            if let livePercent, livePercent > 0 {
                badge = "\(L10n.text("同步中", "Syncing")) \(Int(livePercent))%"
            } else {
                badge = L10n.text("后台同步中", "Syncing in background")
            }
            color = FSDesign.coolAccent(dark: scheme == .dark)
        } else {
            switch status {
            case "synced": badge = L10n.t("已同步"); color = fsSuccess
            case "current": badge = L10n.t("已是最新"); color = fsSuccess
            case "failed": badge = L10n.t("失败"); color = fsDanger
            case "cancelled": badge = L10n.t("已取消"); color = .secondary
            default: badge = L10n.t("从未同步"); color = .secondary
            }
        }
        var notes: [String] = []
        if inProgress, !liveMessage.isEmpty {
            notes.append(liveMessage)
        }
        if !cycle.isEmpty { notes.append(L10n.tf("最近周期 %@", cycle)) }
        if !inProgress {
            if failures > 0 { notes.append(L10n.tf("连续失败 %d 次", failures)) }
            if suspended {
                if !nextRetry.isEmpty {
                    let shortTime = ObservationDate.timestamp(nextRetry).map {
                        let f = DateFormatter()
                        f.dateFormat = "MM-dd HH:mm"
                        return f.string(from: $0)
                    } ?? nextRetry
                    notes.append(L10n.text("退避冷却中 · 预计 \(shortTime) 自动重试", "Cooling down · auto retry at \(shortTime)"))
                } else {
                    notes.append(L10n.text("退避冷却中", "Cooling down"))
                }
            }
        }
        return VStack(alignment: .leading, spacing: 2) {
            HStack(spacing: 10) {
                Text(label).font(.caption.weight(.semibold)).frame(width: 44, alignment: .leading)
                HStack(spacing: 5) {
                    if inProgress {
                        ProgressView()
                            .controlSize(.mini)
                    }
                    Text(badge)
                        .font(.caption2.weight(.medium))
                }
                .foregroundStyle(color)
                .padding(.horizontal, 8)
                .padding(.vertical, 3)
                .background(color.opacity(scheme == .dark ? 0.16 : 0.12), in: Capsule())
                Spacer()
            }
            if !notes.isEmpty {
                Text(notes.joined(separator: " · "))
                    .font(.caption2).foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.leading, 54)
            }
        }
    }

    private var retentionBlock: some View {
        let activeRulesCount = [
            store.retentionGFS, store.retentionECMWF, store.retentionCAMS,
            store.retentionSatelliteDays, store.retentionReportDays, store.retentionMapDays,
        ].filter { !$0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }.count

        return VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text(L10n.t("存储与保留")).font(.headline)
                Spacer()
                if activeRulesCount > 0 {
                    Text(L10n.text("已设 \(activeRulesCount) 项规则", "\(activeRulesCount) rules active"))
                        .font(.caption2.weight(.medium))
                        .foregroundStyle(warm)
                        .padding(.horizontal, 8).padding(.vertical, 3)
                        .background(warm.opacity(0.12), in: Capsule())
                }
            }
            Text(L10n.text(
                "仅展示桌面端当前生效的保留策略；修改或立即清理请在桌面端完成。",
                "Displays active desktop retention rules only; modify or run cleanup on desktop."
            ))
            .font(.caption).foregroundStyle(.secondary)
            .fixedSize(horizontal: false, vertical: true)
            let retentionColumns = Array(
                repeating: GridItem(.flexible(), spacing: 10),
                count: sizeClass == .compact ? 2 : 3
            )
            LazyVGrid(columns: retentionColumns, spacing: 10) {
                readOnlyStatTile(L10n.t("GFS 周期"), value: formatRetention(store.retentionGFS, suffix: L10n.t("个")))
                readOnlyStatTile(L10n.t("EC 周期"), value: formatRetention(store.retentionECMWF, suffix: L10n.t("个")))
                readOnlyStatTile(L10n.t("CAMS 周期"), value: formatRetention(store.retentionCAMS, suffix: L10n.t("个")))
                readOnlyStatTile(L10n.t("卫星数据"), value: formatRetention(store.retentionSatelliteDays, suffix: L10n.t("天")))
                readOnlyStatTile(L10n.t("历史报告"), value: formatRetention(store.retentionReportDays, suffix: L10n.t("天")))
                readOnlyStatTile(L10n.t("报告地图"), value: formatRetention(store.retentionMapDays, suffix: L10n.t("天")))
            }
        }
    }

    private func formatRetention(_ raw: String, suffix: String) -> String {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? L10n.t("不限制") : "\(trimmed) \(suffix)"
    }

    private func readOnlyStatTile(_ title: String, value: String) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(title).font(.caption2).foregroundStyle(.secondary).lineLimit(1)
            Text(value).font(.callout.weight(.medium)).monospacedDigit().lineLimit(1)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 10).padding(.vertical, 8)
        .fireSkySurface(role: .grouped, cornerRadius: 10)
    }

    private var aerosolSourceBlock: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(L10n.text("AOD 数据来源", "AOD Source")).font(.headline)
            HStack {
                Text(L10n.text("AOD 来源", "AOD source")).font(.subheadline)
                Spacer()
                Picker(L10n.text("AOD 来源", "AOD source"), selection: $store.aerosolSource) {
                    Text("CAMS · Copernicus ADS").tag("cams")
                    Text(L10n.text("NASA GEOS-FP（免密钥直连）", "NASA GEOS-FP (No key)")).tag("geos-fp")
                }
                .pickerStyle(.menu)
                .disabled(store.busy)
            }
            Text(L10n.text("CAMS 需在服务端配置 ADS Key；NASA GEOS-FP 通过 HTTPS 免密钥直连。",
                           "CAMS requires a server ADS key; NASA GEOS-FP connects via HTTPS without a key."))
                .font(.caption).foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private var elevationSourceBlock: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(L10n.text("海拔与时区来源", "Elevation & Timezone Source")).font(.headline)
            HStack {
                Text(L10n.text("海拔来源", "Elevation source")).font(.subheadline)
                Spacer()
                Picker(L10n.text("海拔来源", "Elevation source"), selection: Binding(
                    get: { store.elevationSource },
                    set: { store.setElevationSource($0) }
                )) {
                    Text(L10n.text("自动（HTTP 优先，SRTM 兜底）", "Auto (HTTP first, SRTM fallback)")).tag("auto")
                    Text(L10n.text("仅 HTTP（open-meteo）", "HTTP only (open-meteo)")).tag("http")
                    Text(L10n.text("SRTM 离线（本地时区 + 瓦片）", "SRTM offline (local TZ + tiles)")).tag("srtm")
                }
                .pickerStyle(.menu)
                .disabled(store.busy)
            }
            Text(L10n.text("切换后对下一次位置搜索或海拔查询生效；不会清空已显示的预测结果。",
                           "Takes effect on the next location search or metadata lookup."))
                .font(.caption).foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    // MARK: - 高级

    private var advancedSection: some View {
        VStack(alignment: .leading, spacing: 18) {
            VStack(alignment: .leading, spacing: 8) {
                sectionLabel(L10n.text("连接状态", "Connection Status"))
                VStack(spacing: 0) {
                    HStack(spacing: 12) {
                        iconBadge("bolt.horizontal.circle")
                        VStack(alignment: .leading, spacing: 2) {
                            Text(L10n.text("服务端连接", "Server Connection")).font(.subheadline.weight(.medium))
                            Text(store.online
                                 ? L10n.text("已连接 · SSE 实时流优先（支持轮询自动回退）", "Connected · SSE streaming with polling fallback")
                                 : L10n.text("当前未连接", "Offline"))
                                .font(.caption).foregroundStyle(.secondary)
                        }
                        Spacer()
                        Button(L10n.t("重新连接")) { Task { await store.connect() } }
                            .frame(minHeight: 44)
                            .disabled(store.busy || store.probingDownloads || store.remoteTesting)
                    }
                    .padding(.vertical, 12)

                    if !store.remoteWorkspace.isEmpty {
                        Divider().opacity(0.55).padding(.leading, 46)
                        HStack(spacing: 12) {
                            iconBadge("folder")
                            VStack(alignment: .leading, spacing: 2) {
                                Text(L10n.text("服务端数据目录", "Server Data Directory")).font(.subheadline.weight(.medium))
                                Text(store.remoteWorkspace)
                                    .font(.caption.monospaced())
                                    .foregroundStyle(.secondary)
                                    .lineLimit(2)
                                    .textSelection(.enabled)
                            }
                            Spacer()
                        }
                        .padding(.vertical, 12)
                    }
                }
                .padding(.horizontal, 16)
                .fireSkySurface(role: .content, cornerRadius: 14)
            }

            let settingsError = store.errorText(for: .settings)
            if !settingsError.isEmpty {
                HStack(alignment: .top, spacing: 8) {
                    Text(settingsError).font(.callout).foregroundStyle(fsDanger).textSelection(.enabled)
                        .fixedSize(horizontal: false, vertical: true)
                    Spacer(minLength: 4)
                    Button { store.clearError() } label: {
                        Image(systemName: "xmark").font(.caption).foregroundStyle(.secondary)
                            .frame(minWidth: 44, minHeight: 44)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.borderless)
                    .accessibilityLabel(L10n.close)
                }
                .padding(12)
                .background(fsDanger.opacity(0.08), in: RoundedRectangle(cornerRadius: 10))
            }
        }
    }

    private var remoteServerCard: some View {
        VStack(alignment: .leading, spacing: 8) {
            sectionLabel(L10n.text("服务器连接（Mac / CF Tunnel / LAN）", "Server Connection (Mac / CF Tunnel / LAN)"))
            VStack(alignment: .leading, spacing: 12) {
                HStack(spacing: 12) {
                    iconBadge("server.rack")
                    VStack(alignment: .leading, spacing: 2) {
                        Text(L10n.text("FireSky 远程服务器", "FireSky Remote Server")).font(.subheadline.weight(.medium))
                        Text(L10n.text(
                            "直连 Mac / Windows / Docker HTTP 服务，共享预测计算、区域热图、卫星实况与任务历史。",
                            "Connect directly to your Mac, Windows, or Docker server for forecasts, regional maps, nowcasts, and history."
                        ))
                        .font(.caption).foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                    }
                    Spacer()
                }

                Divider().opacity(0.55)

                RemoteServerConnectionForm(showClearConfiguration: true)
            }
            .padding(16)
            .fireSkySurface(role: .content, cornerRadius: 14)
        }
    }

    // MARK: - Helpers

    private var appearanceSubtitle: String {
        switch store.appearance {
        case "light": return L10n.t("浅色")
        case "dark": return L10n.t("深色")
        default: return L10n.t("跟随系统")
        }
    }

    private func categoryTitle(_ key: String) -> String {
        switch key {
        case "通用": return L10n.catGeneral
        case "数据": return L10n.text("服务端", "Server")
        default: return L10n.catAdvanced
        }
    }

    private func categorySymbol(_ key: String) -> String {
        switch key {
        case "通用": return "paintpalette"
        case "数据": return "externaldrive"
        default: return "wrench.and.screwdriver"
        }
    }

    private func sectionLabel(_ title: String) -> some View {
        Text(title).font(.caption.weight(.semibold)).foregroundStyle(.secondary).padding(.leading, 4)
    }

    private func iconBadge(_ symbol: String) -> some View {
        Image(systemName: symbol)
            .fireSkyFont(size: 14, weight: .medium, relativeTo: .callout)
            .foregroundStyle(Color.primary.opacity(0.82))
            .frame(width: 34, height: 34)
            .background(Color.primary.opacity(scheme == .dark ? 0.07 : 0.05),
                        in: RoundedRectangle(cornerRadius: 8))
    }
}
