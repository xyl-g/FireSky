import AppKit
import Charts
import SwiftUI

/// 首次成功路径：统一的单张引导卡，包含四步紧凑导航与直接 CTA。
private struct WorkFirstRunGuide: View {
    @EnvironmentObject private var store: Store
    @Environment(\.colorScheme) private var scheme

    private struct CompactStep: View {
        let number: String
        let symbol: String
        let title: String
        let detail: String
        let action: String
        var disabled = false
        let run: () -> Void

        var body: some View {
            HStack(alignment: .top, spacing: 7) {
                Image(systemName: symbol)
                    .fireSkyFont(size: 12, weight: .semibold, relativeTo: .caption)
                    .foregroundStyle(warm)
                    .frame(width: 16, height: 18)
                VStack(alignment: .leading, spacing: 2) {
                    HStack(spacing: 4) {
                        Text(number)
                            .fireSkyFont(size: 10, weight: .bold, relativeTo: .caption)
                            .monospacedDigit()
                            .foregroundStyle(.secondary)
                        Text(title)
                            .fireSkyFont(size: 11.5, weight: .semibold)
                            .lineLimit(1)
                    }
                    Text(detail)
                        .fireSkyFont(size: 10, relativeTo: .caption)
                        .foregroundStyle(.secondary)
                        .lineLimit(2)
                        .fixedSize(horizontal: false, vertical: true)
                    Button(action) { run() }
                        .buttonStyle(.borderless)
                        .fireSkyFont(size: 10.5, weight: .medium, relativeTo: .caption)
                        .disabled(disabled)
                        .padding(.top, 1)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack(alignment: .center, spacing: 14) {
                FireSkyMarkScene(size: 48)
                VStack(alignment: .leading, spacing: 4) {
                    Text(L10n.text("准备就绪，开始首次朝晚霞预测", "Ready for your first twilight forecast"))
                        .fireSkyFont(size: 15, weight: .semibold, relativeTo: .title3)
                    Text(L10n.text("独立对比 GFS 与 EC（0–2.5 分），并展示太阳方向大气剖面、最佳时刻窗口与逐时台账。",
                                   "Compares GFS & EC independently (0–2.5), with solar atmospheric profile, viewing window, and hourly ledger."))
                        .fireSkyFont(size: 11.5, relativeTo: .caption)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 8)
                Button {
                    store.beginCheck()
                } label: {
                    Label(L10n.text("开始首次预测", "Start First Forecast"), systemImage: "play.fill")
                        .fireSkyFont(size: 12, weight: .semibold)
                        .padding(.horizontal, 14)
                        .padding(.vertical, 8)
                        .foregroundStyle(scheme == .dark ? Color(0x14, 0x14, 0x14) : Color.white)
                        .background(FSDesign.accentGradient(dark: scheme == .dark),
                                    in: RoundedRectangle(cornerRadius: 8))
                }
                .buttonStyle(.plain)
                .disabled(store.busy || !store.online)
                .opacity(store.busy || !store.online ? 0.45 : 1)
                .help(store.busy
                      ? L10n.t("当前有任务正在进行，完成或取消后可开始新预测。")
                      : !store.online ? L10n.t("引擎未连接，请先在右上角重新连接。")
                      : L10n.t("先预检本地数据，确认后开始预测。"))
            }

            Divider().opacity(0.45)

            ViewThatFits(in: .horizontal) {
                HStack(alignment: .top, spacing: 12) {
                    step01
                    Divider().frame(height: 48).opacity(0.4)
                    step02
                    Divider().frame(height: 48).opacity(0.4)
                    step03
                    Divider().frame(height: 48).opacity(0.4)
                    step04
                }
                .frame(minWidth: 660)

                LazyVGrid(columns: [GridItem(.flexible(), spacing: 12), GridItem(.flexible(), spacing: 12)], spacing: 10) {
                    step01
                    step02
                    step03
                    step04
                }
            }

            Text(L10n.t("提示：首次下载量取决于本机缺失的数据集；预检会列出本次所需文件与状态，下载后可随时重新预检。"))
                .fireSkyFont(size: 10, relativeTo: .caption).foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityLabel(L10n.t("首次下载量取决于本机缺失的数据集，预检会列出本次所需文件与状态。"))
        }
        .padding(18)
        .frame(maxWidth: .infinity, alignment: .leading)
        .fireSkySurface(role: .content, emphasized: true)
    }

    private var step01: some View {
        CompactStep(number: "01", symbol: "map", title: L10n.t("选好地点"),
                    detail: L10n.t("搜索、地图选点或选择收藏点"), action: L10n.t("打开地图")) {
            store.showMapPicker = true
        }
    }

    private var step02: some View {
        CompactStep(number: "02", symbol: "location", title: L10n.t("确认位置"),
                    detail: L10n.t(store.metadataReady ? "海拔与时区已确认" : "获取并确认海拔与时区"),
                    action: L10n.t(store.metadataReady ? "调整坐标" : "编辑坐标")) {
            store.editingCoordinates.toggle()
        }
    }

    private var step03: some View {
        CompactStep(number: "03", symbol: "key.horizontal", title: L10n.t("数据源"),
                    detail: store.usesGeosFP
                        ? L10n.t("GEOS-FP · NASA 免密钥")
                        : L10n.t(store.camsConfigured ? "CAMS 已配置" : "CAMS 可选，仍可使用本地数据"),
                    action: store.usesGeosFP
                        ? L10n.t("切换来源")
                        : L10n.t(store.camsConfigured ? "查看配置" : "配置 CAMS")) {
            store.openCAMSSetup()
        }
    }

    private var step04: some View {
        CompactStep(number: "04", symbol: "arrow.down.circle", title: L10n.t("预检与下载"),
                    detail: L10n.t("逐项确认缺失数据，过程中可取消"), action: L10n.t("数据预检"),
                    disabled: store.busy || !store.online) {
            store.beginCheck()
        }
    }
}

/// 行动摘要（交接文档 P0-2）：只读取 Rust 报告字段，不在 SwiftUI 重算科学结果。
/// 双模式并列展示，不平均、不互相填补；缺测与单模式失败都有独立文案。
private struct WorkActionSummaryView: View {
    @EnvironmentObject private var store: Store
    @EnvironmentObject private var reminders: ReminderCenter
    let comparison: ForecastComparison

    private struct ModelSnapshot {
        let model: String
        let level: String
        let best: String
        let window: String
        let limit: String?
    }

    private var snapshots: [ModelSnapshot] {
        ForecastComparison.models.compactMap { model in
            guard let report = comparison.report(model) else { return nil }
            let level = report["peak_quality_level"] as? String
                ?? report["quality_level"] as? String
                ?? L10n.tf("指数 %@ / 2.5", format(comparison.peak(model), digits: 2))
            let rawLimit = (report["quality_components"] as? JSONObject)?["quality_limiting_factor"] as? String
            return ModelSnapshot(model: model,
                                 level: level,
                                 best: timeLabel(report["best_time_local"] as? String),
                                 window: windowLabel(report),
                                 limit: rawLimit?.isEmpty == true ? nil : rawLimit)
        }
    }

    private var failedModels: [String] {
        ForecastComparison.models.filter { comparison.error($0) != nil }
    }

    /// 提醒只读取已发布报告的原始最佳时刻；多模型存在时明确标注依据的模式。
    private var reminderBest: (model: String, time: String)? {
        for model in ForecastComparison.models {
            guard let report = comparison.report(model),
                  let time = report["best_time_local"] as? String, !time.isEmpty else { continue }
            return (model, time)
        }
        return nil
    }

    private var levelsAgree: Bool {
        snapshots.count == 2 && Set(snapshots.map(\.level)).count == 1
    }

    private var headline: String {
        if snapshots.isEmpty {
            return failedModels.isEmpty
                ? L10n.t("完成一次预测后，这里会给出是否值得外出、最佳时刻和主要限制。")
                : L10n.t("两个模式都未完成，暂不能给出观测建议。")
        }
        if snapshots.count == 1 {
            return L10n.tf("仅 %@ 可用：%@",
                           snapshots[0].model.uppercased(),
                           L10n.qualityLevel(snapshots[0].level))
        }
        return levelsAgree
            ? L10n.tf("两个模式结论一致：%@", L10n.qualityLevel(snapshots[0].level))
            : L10n.tf("两个模式结论不同：GFS %@ · EC %@",
                      L10n.qualityLevel(snapshots[0].level),
                      L10n.qualityLevel(snapshots[1].level))
    }

    private var timingText: String {
        guard let first = snapshots.first else { return "" }
        if levelsAgree, snapshots.allSatisfy({ $0.best == first.best && $0.window == first.window }) {
            return L10n.tf("最佳 %@ · 推荐窗口 %@", first.best, first.window)
        }
        return snapshots.map {
            L10n.tf("%@ 最佳 %@ · 窗口 %@", $0.model.uppercased(), $0.best, $0.window)
        }
            .joined(separator: "   ·   ")
    }

    private var notes: [String] {
        var result: [String] = []
        for model in failedModels {
            result.append(L10n.tf("%@ 未完成：%@",
                                  model.uppercased(),
                                  comparison.error(model) ?? L10n.t("未知原因")))
        }
        if snapshots.count == 2,
           let gfsPeak = comparison.peak("gfs"),
           let ecPeak = comparison.peak("ec"),
           abs(gfsPeak - ecPeak) >= 0.45 {
            result.append(L10n.text(
                String(format: "模式分歧提示：GFS (%.2f) 与 EC (%.2f) 差值较大，临近时建议切「卫星实况」核对云区动向。", gfsPeak, ecPeak),
                String(format: "Model divergence: GFS (%.2f) and EC (%.2f) diverge noticeably; check Satellite Nowcast close to the event.", gfsPeak, ecPeak)
            ))
        }
        for snapshot in snapshots {
            if let limit = snapshot.limit {
                result.append(L10n.tf("%@ 主要限制：%@",
                                      snapshot.model.uppercased(),
                                      L10n.qualityLimit(limit)))
            }
        }
        if store.resultParametersStale {
            result.append(L10n.t("当前结果对应旧参数，可点「按新参数重算」更新。"))
        }
        return result
    }

    private var withinNowcastWindow: Bool {
        guard let raw = reminderBest?.time,
              let date = ForecastComparison.parseISO8601(raw) else { return false }
        return abs(date.timeIntervalSinceNow) <= 4 * 3600
    }

    private var exportFilename: String { SummaryExport.suggestedFilename(store) }

    private var exportText: String { SummaryExport.summaryText(store: store, comparison: comparison) }

    private var statusSymbol: String {
        if snapshots.isEmpty { return failedModels.isEmpty ? "sparkles" : "exclamationmark.triangle" }
        return levelsAgree && failedModels.isEmpty ? "checkmark.circle.fill" : "exclamationmark.triangle"
    }

    var body: some View {
        Group {
            if snapshots.isEmpty && failedModels.isEmpty && comparison.result == nil {
                WorkFirstRunGuide()
            } else {
                VStack(alignment: .leading, spacing: 5) {
                    HStack(alignment: .center, spacing: 8) {
                        Image(systemName: statusSymbol)
                            .fireSkyFont(size: 12.5, weight: .semibold, relativeTo: .caption)
                            .foregroundStyle(warm)
                        Text(L10n.t("行动摘要"))
                            .fireSkyFont(size: 10, weight: .semibold, relativeTo: .caption)
                            .foregroundStyle(warm)
                            .padding(.horizontal, 6).padding(.vertical, 2)
                            .background(warm.opacity(0.12), in: Capsule())
                        Text(headline)
                            .fireSkyFont(size: 14, weight: .semibold, relativeTo: .title3)
                            .foregroundStyle(.primary)
                            .fixedSize(horizontal: false, vertical: true)
                            .accessibilityLabel(L10n.tf("结论：%@", headline))
                        Spacer(minLength: 8)
                        if !snapshots.isEmpty {
                            Menu {
                                Button(L10n.text("保存为追霞海报 (PNG)…", "Save Glow Poster (PNG)…")) {
                                    SummaryExport.savePoster(store: store, comparison: comparison)
                                }
                                Button(L10n.text("复制追霞海报图片", "Copy Glow Poster Image")) {
                                    SummaryExport.copyPoster(store: store, comparison: comparison)
                                }
                                Divider()
                                Button(L10n.text("保存为文本文件", "Save as text")) {
                                    SummaryExport.save(exportText, suggestedFilename: exportFilename)
                                }
                                Button(L10n.text("复制摘要", "Copy summary")) {
                                    SummaryExport.copy(exportText)
                                }
                            } label: {
                                Label(L10n.text("导出/分享", "Export"), systemImage: "square.and.arrow.up")
                            }
                            .buttonStyle(.borderless)
                            .font(.system(size: 11))
                            .help(L10n.text("导出追霞 PNG 海报卡或观测摘要文本。",
                                            "Export a shareable PNG glow poster or text summary."))
                            Button {
                                store.starLocation()
                            } label: {
                                Label(L10n.t("收藏该地点"), systemImage: "star")
                            }
                            .buttonStyle(.borderless)
                            .fireSkyFont(size: 11, relativeTo: .caption)
                            .disabled(!store.metadataReady)
                            .help(L10n.t(store.metadataReady
                                         ? "把当前观测点加入收藏"
                                         : "请先确认海拔与时区，再收藏该地点"))
                        }
                    }
                    if !timingText.isEmpty || reminderBest != nil || withinNowcastWindow {
                        ViewThatFits(in: .horizontal) {
                            HStack(alignment: .firstTextBaseline, spacing: 10) {
                                if !timingText.isEmpty {
                                    Text(timingText)
                                        .fireSkyFont(size: 11.5).monospacedDigit()
                                        .foregroundStyle(.secondary)
                                        .lineLimit(1)
                                        .accessibilityLabel(L10n.tf("时间与窗口：%@", timingText))
                                }
                                if let reminderBest {
                                    WorkReminderControl(bestTime: reminderBest.time,
                                                        model: reminderBest.model,
                                                        detail: timingText)
                                }
                                Spacer(minLength: 0)
                                if withinNowcastWindow {
                                    nowcastShortcutButton
                                }
                            }
                            VStack(alignment: .leading, spacing: 4) {
                                if !timingText.isEmpty {
                                    Text(timingText)
                                        .fireSkyFont(size: 11.5).monospacedDigit()
                                        .foregroundStyle(.secondary)
                                        .fixedSize(horizontal: false, vertical: true)
                                        .accessibilityLabel(L10n.tf("时间与窗口：%@", timingText))
                                }
                                HStack(spacing: 8) {
                                    if let reminderBest {
                                        WorkReminderControl(bestTime: reminderBest.time,
                                                            model: reminderBest.model,
                                                            detail: timingText)
                                    }
                                    if withinNowcastWindow {
                                        nowcastShortcutButton
                                    }
                                }
                            }
                        }
                    }
                    if !notes.isEmpty {
                        VStack(alignment: .leading, spacing: 2) {
                            ForEach(notes, id: \.self) { note in
                                Text(note)
                                    .fireSkyFont(size: 10.5, relativeTo: .caption)
                                    .foregroundStyle(.orange)
                                    .fixedSize(horizontal: false, vertical: true)
                                    .accessibilityLabel(note)
                            }
                        }
                        .padding(.horizontal, 8).padding(.vertical, 4)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(Color.orange.opacity(0.09), in: RoundedRectangle(cornerRadius: 6))
                    }
                }
                .padding(.horizontal, 12).padding(.vertical, 9)
                .frame(maxWidth: .infinity, alignment: .leading)
                .fireSkySurface(role: .content, emphasized: !snapshots.isEmpty)
            }
        }
    }

    private var nowcastShortcutButton: some View {
        Button {
            store.page = .nowcast
        } label: {
            Label(
                L10n.text("4h 临近窗口 · 切卫星实况", "4h window · Satellite Nowcast"),
                systemImage: "antenna.radiowaves.left.and.right"
            )
            .font(.system(size: 10.5, weight: .medium))
        }
        .buttonStyle(.bordered)
        .controlSize(.mini)
        .tint(coolAccent)
    }
}

private struct WorkReminderControl: View {
    @EnvironmentObject private var store: Store
    @EnvironmentObject private var reminders: ReminderCenter
    let bestTime: String?
    let model: String
    let detail: String

    private final class ActionState: ObservableObject {
        @Published var busy = false
        @Published var message: String?
    }
    @StateObject private var action = ActionState()

    private let minutesBefore = 30

    private var timeZone: TimeZone { TimeZone(identifier: store.timezone) ?? .current }
    private var reminderKey: String {
        [store.name, String(store.lat), String(store.lon),
         store.targetDateLabel, store.phenomenon, model, bestTime ?? ""].joined(separator: "|")
    }
    private var isCurrentScheduled: Bool { reminders.scheduled?.key == reminderKey }

    var body: some View {
        Group {
            if let fireDate = parsedBestTime {
                if fireDate.addingTimeInterval(-Double(minutesBefore * 60)) <= Date() {
                    Text(L10n.text("该结果的最佳时刻已过，无法设置提醒。", "This result's best time has passed; no reminder can be set."))
                        .font(.system(size: 10)).foregroundStyle(.secondary)
                } else {
                    reminderContent(fireDate: fireDate)
                }
            } else {
                EmptyView()
            }
        }
    }

    @ViewBuilder
    private func reminderContent(fireDate: Date) -> some View {
        let hintText = String(format: L10n.text("依据 %1$@ 最佳时刻，提前 %2$d 分钟通知；时区 %3$@。可在此取消，也可在系统通知设置中关闭。",
                                                "Based on %1$@ best time, notify %2$d min earlier; time zone %3$@. Cancel here or in Notification settings."),
                              model.uppercased(), minutesBefore, store.timezone)
        VStack(alignment: .leading, spacing: 3) {
            switch reminders.permission {
            case .authorized:
                if isCurrentScheduled, let scheduled = reminders.scheduled {
                    HStack(spacing: 6) {
                        Image(systemName: "bell.badge.fill").foregroundStyle(warm)
                        Text(String(format: L10n.text("已设置提醒 · %1$@ 通知（提前 %2$d 分钟）",
                                                       "Reminder set · %1$@ (%2$d min before)"),
                                    scheduledTime(scheduled.fireDate), minutesBefore))
                            .font(.system(size: 10))
                        Button(L10n.text("取消提醒", "Cancel reminder")) { reminders.cancel() }
                            .buttonStyle(.borderless).font(.system(size: 10))
                            .accessibilityLabel(L10n.text("取消提醒", "Cancel reminder"))
                    }
                    .help(hintText)
                } else {
                    Button {
                        schedule(fireDate: fireDate)
                    } label: {
                        Label(reminders.scheduled == nil
                              ? L10n.text("设置最佳时刻提醒", "Remind me before the best time")
                              : L10n.text("替换为当前结果提醒", "Replace with this result reminder"),
                              systemImage: "bell")
                            .font(.system(size: 10))
                    }
                    .buttonStyle(.borderless)
                    .disabled(action.busy)
                    .help(hintText)
                }
            case .denied:
                HStack(spacing: 6) {
                    Text(L10n.text("通知权限已关闭", "Notifications are off"))
                        .font(.system(size: 10)).foregroundStyle(.secondary)
                    Button(L10n.text("打开系统通知设置", "Open notification settings")) {
                        reminders.openSystemSettings()
                    }
                    .buttonStyle(.borderless).font(.system(size: 10))
                }
                .help(hintText)
            case .unknown, .notDetermined:
                Button {
                    requestAndSchedule(fireDate: fireDate)
                } label: {
                    Label(L10n.text("开启最佳时刻提醒", "Enable best-time reminder"), systemImage: "bell.badge")
                        .font(.system(size: 10))
                }
                .buttonStyle(.borderless)
                .disabled(action.busy)
                .help(hintText)
            }
            if let message = action.message {
                Text(message).font(.system(size: 9)).foregroundStyle(.orange)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private var parsedBestTime: Date? {
        guard let bestTime else { return nil }
        return ForecastComparison.parseISO8601(bestTime)
    }

    private func scheduledTime(_ date: Date) -> String {
        let formatter = DateFormatter()
        formatter.timeZone = timeZone
        formatter.dateStyle = .short
        formatter.timeStyle = .short
        return formatter.string(from: date)
    }

    private func requestAndSchedule(fireDate: Date) {
        action.busy = true
        action.message = nil
        reminders.requestAuthorization { [weak action] granted in
            guard granted else {
                action?.busy = false
                action?.message = L10n.text("未获得通知权限；可在系统设置中开启。",
                                            "Notification permission was not granted; enable it in System Settings.")
                return
            }
            schedule(fireDate: fireDate)
        }
    }

    private func schedule(fireDate: Date) {
        action.busy = true
        action.message = nil
        let body = "\(store.name) · \(store.resultPhenomenonLabel)\(detail.isEmpty ? "" : "\n\(detail)")"
        reminders.schedule(
            key: reminderKey,
            title: L10n.text("FireSky 观测提醒", "FireSky observation reminder"),
            body: body,
            fireDate: fireDate,
            minutesBefore: minutesBefore,
            timeZone: timeZone
        ) { [weak action] success, message in
            action?.busy = false
            action?.message = success ? nil : message
        }
    }
}

struct WorkHeroView: View {
    @EnvironmentObject private var store: Store
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    private var comparison: ForecastComparison { store.pointComparison }
    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if comparison.result != nil && store.resultTab != "概览" {
                analysisContext
            } else {
                WorkActionSummaryView(comparison: comparison)
                if comparison.result != nil {
                    VStack(alignment: .leading, spacing: 8) {
                        HStack(alignment: .firstTextBaseline, spacing: 6) {
                            Text(L10n.t("模式结果")).fireSkyFont(size: 12, weight: .semibold)
                            Text("·").foregroundStyle(.secondary)
                            // 标题跟随结果原始参数，而不是当前表单。
                            Text("\(store.resultTitle) \(L10n.t(store.resultPhenomenonLabel))")
                                .fireSkyFont(size: 11, relativeTo: .caption)
                                .foregroundStyle(.secondary)
                                .lineLimit(1)
                                .truncationMode(.tail)
                            Spacer(minLength: 0)
                        }
                        WorkStaleResultBanner()
                        HStack(alignment: .top, spacing: 14) {
                            summary("gfs").frame(maxWidth: .infinity, alignment: .leading)
                            Divider().opacity(0.5)
                            summary("ec").frame(maxWidth: .infinity, alignment: .leading)
                        }
                    }
                    .padding(11)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .workSurface()
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var analysisContext: some View {
        VStack(alignment: .leading, spacing: 5) {
            Text("\(store.resultTitle) \(L10n.t(store.resultPhenomenonLabel))")
                .fireSkyFont(size: 11, relativeTo: .caption)
                .foregroundStyle(.secondary)
                .lineLimit(1)
                .truncationMode(.tail)
            WorkStaleResultBanner()
            if dynamicTypeSize.isAccessibilitySize {
                VStack(alignment: .leading, spacing: 6) {
                    analysisModelSummary("gfs")
                    Divider().opacity(0.45)
                    analysisModelSummary("ec")
                }
            } else {
                HStack(alignment: .top, spacing: 12) {
                    analysisModelSummary("gfs")
                        .frame(maxWidth: .infinity, alignment: .leading)
                    Divider().frame(maxHeight: 44).opacity(0.5)
                    analysisModelSummary("ec")
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
        }
        .padding(.horizontal, 12).padding(.vertical, 8)
        .frame(maxWidth: .infinity, alignment: .leading)
        .workSurface()
    }

    private func analysisModelSummary(_ model: String) -> some View {
        VStack(alignment: .leading, spacing: 3) {
            HStack(spacing: 8) {
                HStack(spacing: 4) {
                    Circle().fill(modelColor(model)).frame(width: 6, height: 6)
                    Text(model.uppercased()).foregroundStyle(modelColor(model))
                }
                Text(format(comparison.peak(model), digits: 2) + " / 2.5")
                    .monospacedDigit()
                Spacer(minLength: 0)
                Text(timeLabel(comparison.report(model)?["best_time_local"] as? String))
                    .monospacedDigit()
                    .help(L10n.t("最佳时刻"))
                    .accessibilityLabel(L10n.t("最佳时刻") + " " +
                        timeLabel(comparison.report(model)?["best_time_local"] as? String))
            }
            .fireSkyFont(size: 12, weight: .semibold)
            Text(L10n.status(comparison.status(model)))
                .fireSkyFont(size: 10.5, relativeTo: .caption)
                .foregroundStyle(comparison.error(model) == nil ? Color.secondary : Color.red)
                .fixedSize(horizontal: false, vertical: true)
            if let error = comparison.error(model) {
                Text(error).fireSkyFont(size: 10.5, relativeTo: .caption)
                    .foregroundStyle(.red).textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .help(modelSourceNote(model, report: comparison.report(model), usesGeosFP: store.usesGeosFP))
        .accessibilityElement(children: .combine)
    }

    private func summary(_ model: String) -> some View {
        let report = comparison.report(model)
        let quality = comparison.peak(model)
        let sourceNote = modelSourceNote(model, report: report, usesGeosFP: store.usesGeosFP)
        return VStack(alignment: .leading, spacing: 5) {
            HStack {
                Circle().fill(modelColor(model)).frame(width: 6, height: 6)
                Text(model.uppercased()).fireSkyFont(size: 11.5, weight: .semibold)
                    .foregroundStyle(modelColor(model))
                Spacer(minLength: 4)
                Text(L10n.status(comparison.status(model)))
                    .fireSkyFont(size: 10.5, relativeTo: .caption)
                    .foregroundStyle(comparison.error(model) == nil ? Color.secondary : Color.red)
                    .lineLimit(1)
            }
            HStack(alignment: .top, spacing: 10) {
                VStack(alignment: .leading, spacing: 3) {
                    HStack(alignment: .firstTextBaseline, spacing: 4) {
                        Text(format(quality, digits: 2)).fireSkyFont(size: 26, weight: .semibold, relativeTo: .title)
                            .monospacedDigit().foregroundStyle(quality == nil ? Color.secondary : Color.primary)
                            .lineLimit(1).minimumScaleFactor(0.8)
                        Text("/ 2.5").fireSkyFont(size: 10, relativeTo: .caption).foregroundStyle(.secondary)
                    }
                    GeometryReader { geo in
                        let fraction = quality.map { min(max($0 / 2.5, 0), 1) } ?? 0
                        ZStack(alignment: .leading) {
                            Capsule().fill(Color.secondary.opacity(0.16))
                            if quality != nil {
                                Capsule()
                                    .fill(modelColor(model))
                                    .frame(width: max(3, geo.size.width * CGFloat(fraction)))
                            }
                        }
                    }
                    .frame(width: 96, height: 4)
                    Text(L10n.qualityLevel(report?["peak_quality_level"] as? String
                        ?? report?["quality_level"] as? String ?? L10n.t("峰值质量指数")))
                        .fireSkyFont(size: 10.5, relativeTo: .caption)
                        .foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 0)
                VStack(alignment: .trailing, spacing: 2) {
                    Text(L10n.t("最佳时刻")).fireSkyFont(size: 10.5, relativeTo: .caption)
                        .foregroundStyle(.secondary)
                    Text(timeLabel(report?["best_time_local"] as? String))
                        .fireSkyFont(size: 18, weight: .semibold, relativeTo: .title3).monospacedDigit()
                }
            }
            SkyTimeline(report: report, timezone: store.timezone)
            ViewThatFits(in: .horizontal) {
                HStack(alignment: .top, spacing: 4) {
                    if let cycle = cycleLabel(model, report) {
                        Text(L10n.tf("起报 %@", cycle))
                            .lineLimit(1).workChip()
                    }
                    pressureFamilyChip(model, report)
                    cloudGenusChip(report)
                }
                VStack(alignment: .leading, spacing: 4) {
                    if let cycle = cycleLabel(model, report) {
                        Text(L10n.tf("起报 %@", cycle)).workChip()
                    }
                    HStack(spacing: 4) {
                        pressureFamilyChip(model, report)
                        cloudGenusChip(report)
                    }
                }
            }
            .fireSkyFont(size: 10, relativeTo: .caption).foregroundStyle(.secondary)
            Text(sourceNote)
                .fireSkyFont(size: 10, relativeTo: .caption).foregroundStyle(.secondary)
                .lineLimit(1)
                .truncationMode(.tail)
                .help(sourceNote)
            if let message = comparison.error(model) {
                Text(message).fireSkyFont(size: 10.5, relativeTo: .caption)
                    .foregroundStyle(.red).fixedSize(horizontal: false, vertical: true)
                    .help(message).textSelection(.enabled)
            }
        }
        .frame(maxWidth: .infinity, alignment: .topLeading)
        .fixedSize(horizontal: false, vertical: true)
        .accessibilityElement(children: .contain).accessibilityLabel(model.uppercased())
    }

    private func pressureFamilyChip(_ model: String, _ report: JSONObject?) -> some View {
        Text(L10n.t(report == nil ? "未预测" : familyLabel(report?["dominant_burnable_pressure_family"])))
            .lineLimit(2).fixedSize(horizontal: false, vertical: true).workChip()
            .help(L10n.t(report == nil
                         ? "尚未运行预测；完成一次预测后显示主导可烧压力族。"
                         : "主导可烧压力族（来自本次预测结果）"))
    }

    @ViewBuilder
    private func cloudGenusChip(_ report: JSONObject?) -> some View {
        if let text = cloudGenusBrief(report?["cloud_genus_proxy"] as? JSONObject) {
            Text(text)
                .lineLimit(1).fixedSize(horizontal: false, vertical: true).workChip()
                .help(L10n.text("依据压力层、相态与云层几何的模型云属代理，不代表卫星或人工云属观测。",
                                "Model-based cloud genus proxy from pressure, phase, and layer geometry; not a satellite or human observation."))
        }
    }
}

private func cloudGenusBrief(_ proxy: JSONObject?) -> String? {
    guard let proxy else { return nil }
    let label = proxy["label"] as? String ?? "unknown"
    let pct: String = {
        guard let conf = number(proxy["confidence"]), (0.0...1.0).contains(conf) else { return "" }
        return " \(Int((conf * 100).rounded()))%"
    }()
    if label != "unknown", !label.isEmpty {
        return L10n.text("\(genusLabel(label))（代理\(pct)）", "\(genusLabel(label)) (proxy\(pct))")
    }
    if let compatible = proxy["compatible_genera"] as? [String], !compatible.isEmpty {
        return L10n.text("云属未定", "Cloud genus unresolved")
    }
    return nil
}

private let metricSpec: [(String, String, String)] = [
    ("burnable", "有效可烧云量", "有效可烧云占比"),
    ("material", "云质厚度", "云体材质负载"),
    ("brightness", "亮度色彩", "霞光亮度与色彩评分"),
    ("cloud_layer", "主要云层", "云底–云顶 AGL"),
    ("aod", "AOD 550", "气溶胶光学厚度 · 通透度"),
    ("incoming", "入射受光", "太阳入射照亮云体的因子"),
    ("contrast", "返程对比度", "观测者视线大气对比因子"),
    ("duration", "持续时长", "核心观赏窗口 · 分钟"),
    ("confidence", "输入支持度", "输入覆盖与几何支持 · 非命中概率"),
    ("convective", "对流风险", "模式对流风险指标 · 非事件概率"),
]

private final class ResultsOverlayState: ObservableObject {
    @Published var showDiagnostics = false
}

struct WorkResultsView: View {
    @EnvironmentObject private var store: Store
    @Environment(\.colorScheme) private var scheme
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @StateObject private var overlay = ResultsOverlayState()
    private var comparison: ForecastComparison { store.pointComparison }
    private var report: JSONObject? { comparison.report(store.selectedModel) }
    var body: some View {
        Group {
            if comparison.result == nil {
                if dynamicTypeSize.isAccessibilitySize {
                    WorkHeroView()
                } else {
                    ScrollView {
                        WorkHeroView()
                            .padding(.horizontal, 6)
                            .padding(.top, 2)
                            .padding(.bottom, 8)
                    }
                    .padding(.horizontal, -6)
                    .padding(.top, -2)
                    .defaultScrollAnchor(.top)
                    .scrollIndicators(.hidden)
                }
            } else if dynamicTypeSize.isAccessibilitySize {
                VStack(alignment: .leading, spacing: 10) {
                    WorkHeroView()
                    pinnedTabBar
                    tabBody
                }
            } else {
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 10, pinnedViews: [.sectionHeaders]) {
                        WorkHeroView()
                        Section {
                            tabBody
                        } header: {
                            pinnedTabBar
                        }
                    }
                    .padding(.horizontal, 6)
                    .padding(.top, 2)
                    .padding(.bottom, 8)
                }
                .padding(.horizontal, -6)
                .padding(.top, -2)
                .defaultScrollAnchor(.top)
                .scrollIndicators(.hidden)
            }
        }
        .sheet(isPresented: $overlay.showDiagnostics) {
            VStack(spacing: 0) {
                HStack(spacing: 10) {
                    Text(L10n.t("诊断与时间窗"))
                        .fireSkyFont(size: 13.5, weight: .semibold)
                    Spacer()
                    WorkSegments(options: ForecastComparison.models, titles: ["GFS", "EC"], selection: $store.selectedModel)
                        .frame(width: 124)
                    Button(L10n.close) { overlay.showDiagnostics = false }
                        .buttonStyle(.borderless)
                        .keyboardShortcut(.cancelAction)
                }
                .padding(.horizontal, 16).padding(.vertical, 10)
                Divider()
                ScrollView {
                    if let message = comparison.error(store.selectedModel) {
                        Text(L10n.tf("%@ 未完成：%@", store.selectedModel.uppercased(), message))
                            .fireSkyFont(size: 12).foregroundStyle(.red)
                            .fixedSize(horizontal: false, vertical: true).textSelection(.enabled)
                            .padding(16).frame(maxWidth: .infinity, alignment: .leading)
                    } else {
                        WorkDiagnosticView(report: report, profile: false)
                            .padding(14)
                    }
                }
            }
            .frame(minWidth: 580, minHeight: 520)
            .tint(warm)
        }
    }

    private var pinnedTabBar: some View {
        HStack(alignment: .center, spacing: 10) {
            WorkAnalysisTabs()
            Spacer(minLength: 8)
            if store.resultTab != "概览" {
                HStack(spacing: 8) {
                    Text(L10n.status(comparison.status(store.selectedModel)))
                        .fireSkyFont(size: 10, relativeTo: .caption).foregroundStyle(.secondary)
                    WorkSegments(options: ForecastComparison.models, titles: ["GFS", "EC"], selection: $store.selectedModel)
                        .frame(width: 124)
                }
            }
            if comparison.result != nil {
                Button {
                    overlay.showDiagnostics = true
                } label: {
                    Label(L10n.t("诊断"), systemImage: "info.circle")
                        .fireSkyFont(size: 11, weight: .medium, relativeTo: .caption)
                        .foregroundStyle(.secondary)
                        .padding(.horizontal, 10).padding(.vertical, 5)
                        .background(Color.primary.opacity(scheme == .dark ? 0.08 : 0.055), in: Capsule())
                        .overlay {
                            Capsule().strokeBorder(Color.primary.opacity(0.08), lineWidth: 0.5)
                        }
                }
                .buttonStyle(.plain)
                .help(L10n.t("查看技术诊断与时间窗元数据"))
            }
        }
        .padding(.vertical, 6)
        .padding(.horizontal, 8)
        .frame(maxWidth: .infinity, alignment: .leading)
        .fireSkySurface(role: .navigation, cornerRadius: 12)
    }

    @ViewBuilder
    private var tabBody: some View {
        if store.resultTab == "概览" {
            VStack(spacing: 10) {
                panelCloudAndColor
                panelAtmosphericAndReliability
                WorkSpectralAndRadarRow(comparison: comparison, selectedModel: $store.selectedModel)
                WorkQualityBreakdownView(comparison: comparison)
                WorkComparisonCurveView(comparison: comparison, timezone: store.timezone)
            }
        } else if let message = comparison.error(store.selectedModel) {
            Text(L10n.tf("%@ 未完成：%@", store.selectedModel.uppercased(), message))
                .fireSkyFont(size: 12).foregroundStyle(.red)
                .fixedSize(horizontal: false, vertical: true).textSelection(.enabled)
                .padding(16).frame(maxWidth: .infinity, alignment: .leading).workSurface()
        } else if report == nil, comparison.result != nil {
            Text(L10n.tf("%@ 暂无结果", store.selectedModel.uppercased()))
                .fireSkyFont(size: 12)
                .foregroundStyle(.secondary).padding(24)
        } else if store.resultTab == "逐时台账" {
            WorkLedgerView(report: report,
                           bestTime: report?["best_time_local"] as? String,
                           selectedTime: $store.pointSelectedTime)
        } else if store.resultTab == "大气剖面" {
            WorkProfileTabView(report: report)
        } else {
            WorkDiagnosticView(report: report, profile: false)
        }
    }

    private var panelCloudAndColor: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(L10n.t("云况与色彩"))
                .fireSkyFont(size: 10.5, weight: .semibold, relativeTo: .caption)
                .foregroundStyle(.secondary)
            ViewThatFits(in: .horizontal) {
                HStack(alignment: .top, spacing: 0) {
                    ForEach(0..<4, id: \.self) { offset in
                        if offset > 0 { Divider().opacity(0.45) }
                        metricCell(metricSpec[offset])
                            .padding(.leading, offset == 0 ? 0 : 10)
                            .padding(.trailing, offset == 3 ? 0 : 10)
                            .frame(maxWidth: .infinity, alignment: .topLeading)
                    }
                }
                .frame(minWidth: 740)

                VStack(spacing: 8) {
                    HStack(alignment: .top, spacing: 0) {
                        metricCell(metricSpec[0]).padding(.trailing, 10).frame(maxWidth: .infinity, alignment: .topLeading)
                        Divider().opacity(0.45)
                        metricCell(metricSpec[1]).padding(.leading, 10).frame(maxWidth: .infinity, alignment: .topLeading)
                    }
                    Divider().opacity(0.45)
                    HStack(alignment: .top, spacing: 0) {
                        metricCell(metricSpec[2]).padding(.trailing, 10).frame(maxWidth: .infinity, alignment: .topLeading)
                        Divider().opacity(0.45)
                        metricCell(metricSpec[3]).padding(.leading, 10).frame(maxWidth: .infinity, alignment: .topLeading)
                    }
                }
            }
        }
        .padding(11)
        .frame(maxWidth: .infinity, alignment: .leading)
        .workSurface()
    }

    private var panelAtmosphericAndReliability: some View {
        ViewThatFits(in: .horizontal) {
            HStack(alignment: .top, spacing: 10) {
                threeColumnGroupCard(title: "大气光学", range: 4..<7)
                    .frame(minWidth: 410, maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                threeColumnGroupCard(title: "时效与可靠性", range: 7..<10)
                    .frame(minWidth: 410, maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            }
            VStack(spacing: 8) {
                threeColumnGroupCard(title: "大气光学", range: 4..<7)
                threeColumnGroupCard(title: "时效与可靠性", range: 7..<10)
            }
        }
    }

    private func threeColumnGroupCard(title: String, range: Range<Int>) -> some View {
        let specs = Array(metricSpec[range])
        return VStack(alignment: .leading, spacing: 8) {
            Text(L10n.t(title))
                .fireSkyFont(size: 10.5, weight: .semibold, relativeTo: .caption)
                .foregroundStyle(.secondary)
            HStack(alignment: .top, spacing: 0) {
                ForEach(Array(specs.enumerated()), id: \.element.0) { idx, spec in
                    if idx > 0 { Divider().opacity(0.45) }
                    metricCell(spec)
                        .padding(.leading, idx == 0 ? 0 : 10)
                        .padding(.trailing, idx == specs.count - 1 ? 0 : 10)
                        .frame(maxWidth: .infinity, alignment: .topLeading)
                }
            }
        }
        .padding(11)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .workSurface()
    }

    private func metricCell(_ spec: (String, String, String)) -> some View {
        let captionText = L10n.t(spec.0 == "aod" ? comparison.aod.caption : spec.2)
        return VStack(alignment: .leading, spacing: 4) {
            Text(L10n.t(spec.1))
                .fireSkyFont(size: 11, weight: .medium, relativeTo: .caption)
                .foregroundStyle(.primary.opacity(0.84))
                .lineLimit(1)
            if spec.0 == "aod" {
                WorkAODValue(summary: comparison.aod)
            } else if spec.0 == "cloud_layer" {
                VStack(alignment: .leading, spacing: 2.5) {
                    ForEach(ForecastComparison.models, id: \.self) { model in
                        let modelReport = comparison.report(model)
                        let genus = cloudGenusBrief(modelReport?["cloud_genus_proxy"] as? JSONObject)
                        HStack(alignment: .firstTextBaseline, spacing: 4) {
                            Text(model.uppercased())
                                .fireSkyFont(size: 9.5, weight: .semibold, relativeTo: .caption)
                                .foregroundStyle(modelColor(model))
                                .frame(width: 24, alignment: .leading)
                            Text(metricValue(spec.0, modelReport))
                                .fireSkyFont(size: 12.5, weight: .semibold)
                                .monospacedDigit()
                                .lineLimit(1).minimumScaleFactor(0.75)
                            if let genus {
                                Text(genus)
                                    .fireSkyFont(size: 9.5, relativeTo: .caption)
                                    .foregroundStyle(.secondary)
                                    .lineLimit(1)
                                    .truncationMode(.tail)
                            }
                        }
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            } else {
                HStack(spacing: 8) {
                    ForEach(ForecastComparison.models, id: \.self) { model in
                        VStack(alignment: .leading, spacing: 1.5) {
                            Text(model.uppercased())
                                .fireSkyFont(size: 9.5, weight: .semibold, relativeTo: .caption)
                                .foregroundStyle(modelColor(model))
                            Text(metricValue(spec.0, comparison.report(model)))
                                .fireSkyFont(size: 16, weight: .semibold, relativeTo: .title3)
                                .monospacedDigit()
                                .foregroundStyle(comparison.report(model) == nil ? Color.secondary : Color.primary)
                                .lineLimit(1).minimumScaleFactor(0.8)
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
            }
            Text(captionText)
                .fireSkyFont(size: 9.5, relativeTo: .caption)
                .foregroundStyle(.secondary)
                .lineLimit(1)
                .minimumScaleFactor(0.82)
                .help(captionText)
        }
    }
}

private final class BreakdownDisclosureState: ObservableObject {
    @Published var expanded = false
}

private struct WorkQualityBreakdownView: View {
    let comparison: ForecastComparison
    @StateObject private var disclosure = BreakdownDisclosureState()

    private struct CellContent {
        let primary: String
        let detail: String
        let primaryColor: Color
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            headerBar
            Divider().opacity(0.45)
            comparisonTable
            if let limitSummary = limitingFactorSummary {
                Text(limitSummary)
                    .fireSkyFont(size: 10, relativeTo: .caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(2)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.top, 1)
            }
            if disclosure.expanded {
                Divider().opacity(0.45)
                expandedDetails
            }
        }
        .padding(11)
        .frame(maxWidth: .infinity, alignment: .leading)
        .workSurface()
    }

    private var headerBar: some View {
        ViewThatFits(in: .horizontal) {
            HStack(alignment: .center, spacing: 10) {
                Text(L10n.t("评分组成")).fireSkyFont(size: 12.5, weight: .semibold)
                HStack(spacing: 10) {
                    ForEach(ForecastComparison.models, id: \.self) { model in
                        modelSummaryBadge(model)
                    }
                }
                Spacer(minLength: 8)
                disclosureButton
            }
            VStack(alignment: .leading, spacing: 5) {
                HStack {
                    Text(L10n.t("评分组成")).fireSkyFont(size: 12.5, weight: .semibold)
                    Spacer()
                    disclosureButton
                }
                HStack(spacing: 10) {
                    ForEach(ForecastComparison.models, id: \.self) { model in
                        modelSummaryBadge(model)
                    }
                }
            }
        }
    }

    private var disclosureButton: some View {
        Button {
            disclosure.expanded.toggle()
        } label: {
            Label(L10n.t("详情与口径"), systemImage: disclosure.expanded ? "chevron.up" : "chevron.down")
                .fireSkyFont(size: 10, weight: .medium, relativeTo: .caption)
                .foregroundStyle(.secondary)
        }
        .buttonStyle(.borderless)
    }

    @ViewBuilder
    private func modelSummaryBadge(_ model: String) -> some View {
        if let report = comparison.report(model) {
            HStack(spacing: 5) {
                Circle().fill(modelColor(model)).frame(width: 6, height: 6)
                Text(model.uppercased()).fireSkyFont(size: 10.5, weight: .semibold)
                Text("\(format(report["quality_index"], digits: 3)) / 2.5")
                    .fireSkyFont(size: 11, weight: .semibold).monospacedDigit()
                    .foregroundStyle(modelColor(model))
                if let level = report["quality_level"] as? String, !level.isEmpty {
                    Text(L10n.qualityLevel(level))
                        .fireSkyFont(size: 10, relativeTo: .caption).foregroundStyle(.secondary)
                        .lineLimit(1)
                }
            }
        } else if comparison.error(model) != nil {
            HStack(spacing: 4) {
                Circle().fill(Color.red.opacity(0.8)).frame(width: 6, height: 6)
                Text(L10n.tf("%@ 未完成", model.uppercased()))
                    .fireSkyFont(size: 10, relativeTo: .caption).foregroundStyle(.red)
            }
        } else {
            HStack(spacing: 4) {
                Circle().fill(Color.secondary.opacity(0.5)).frame(width: 6, height: 6)
                Text(L10n.tf("%@ 暂无结果", model.uppercased()))
                    .fireSkyFont(size: 10, relativeTo: .caption).foregroundStyle(.secondary)
            }
        }
    }

    private var comparisonTable: some View {
        VStack(spacing: 0) {
            HStack(spacing: 10) {
                Text(L10n.t("评分项"))
                    .frame(width: 98, alignment: .leading)
                ForEach(ForecastComparison.models, id: \.self) { model in
                    HStack(spacing: 4) {
                        Circle().fill(modelColor(model)).frame(width: 5, height: 5)
                        Text(model.uppercased())
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
            .fireSkyFont(size: 10, weight: .semibold, relativeTo: .caption)
            .foregroundStyle(.secondary)
            .padding(.bottom, 5)

            ForEach(0..<8, id: \.self) { idx in
                Divider().opacity(0.38)
                metricRow(idx)
            }
        }
    }

    private func rowTitle(_ idx: Int) -> String {
        switch idx {
        case 0: return L10n.t("云量基础分")
        case 1: return L10n.t("可烧云占比")
        case 2: return L10n.t("入射遮挡")
        case 3: return L10n.t("持续时间修正")
        case 4: return L10n.t("入射 AOD 修正")
        case 5: return L10n.t("观测 AOD 修正")
        case 6: return L10n.text("材质修正", "Material Adjustment")
        default: return L10n.text("近地天气修正", "Surface Weather")
        }
    }

    private func metricRow(_ idx: Int) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Text(rowTitle(idx))
                .fireSkyFont(size: 10.5, relativeTo: .caption)
                .foregroundStyle(.secondary)
                .frame(width: 98, alignment: .leading)
            ForEach(ForecastComparison.models, id: \.self) { model in
                modelMetricCell(idx: idx, report: comparison.report(model))
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .padding(.vertical, 5)
    }

    @ViewBuilder
    private func modelMetricCell(idx: Int, report: JSONObject?) -> some View {
        if let report {
            let content = cellContent(idx: idx, report: report)
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                Text(content.primary)
                    .fireSkyFont(size: 11, weight: .semibold)
                    .monospacedDigit()
                    .foregroundStyle(content.primaryColor)
                    .frame(minWidth: 46, alignment: .leading)
                Text(content.detail)
                    .fireSkyFont(size: 10, relativeTo: .caption)
                    .monospacedDigit()
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .minimumScaleFactor(0.82)
            }
        } else {
            Text("—")
                .fireSkyFont(size: 10.5)
                .foregroundStyle(.secondary)
        }
    }

    private func cellContent(idx: Int, report: JSONObject) -> CellContent {
        let c = report["quality_components"] as? JSONObject ?? [:]
        switch idx {
        case 0:
            let delta = signedDelta(c["coverage_base_score"] ?? c["coverage_score"])
            let load = format(c["forward_burnable_cloud_load_effective"] ?? c["forward_burnable_cloud_load_peak"], digits: 2)
            return CellContent(
                primary: delta ?? "—",
                detail: L10n.text("有效 \(ratioText(c["burnable_cloud_coverage_effective"])) · 载荷 \(load)",
                                  "Eff. \(ratioText(c["burnable_cloud_coverage_effective"])) · load \(load)"),
                primaryColor: deltaColor(delta)
            )
        case 1:
            let angle = number(c["forward_sector_half_angle_deg"])
            let scope = angle.map { value -> (String, String) in
                if value >= 179.5 { return ("全天", "All-sky") }
                if value >= 89.5 { return ("太阳前向半天", "Solar-facing hemisphere") }
                return ("太阳方向扇区", "Solar-direction sector")
            } ?? ("前方", "Forward")
            return CellContent(
                primary: ratioText(c["forward_burnable_cloud_ratio_peak"]),
                detail: L10n.text("\(scope.0)可烧 \(ratioText(c["forward_burnable_cloud_field_amount_peak"])) / \(scope.0)总云 \(ratioText(c["forward_view_cloud_field_amount_peak"]))",
                                  "\(scope.1) burnable \(ratioText(c["forward_burnable_cloud_field_amount_peak"])) / total \(ratioText(c["forward_view_cloud_field_amount_peak"]))"),
                primaryColor: .primary
            )
        case 2:
            return CellContent(
                primary: ratioText(c["solar_incoming_block_risk_at_best_cloud"] ?? c["solar_incoming_block_risk_mean"]),
                detail: L10n.t("已计入可烧量"),
                primaryColor: .primary
            )
        case 3:
            let delta = signedDelta(c["duration_adjustment"])
            let mins = format(report["duration_minutes"] ?? c["duration_minutes"], digits: 0)
            return CellContent(
                primary: delta ?? "—",
                detail: L10n.text("\(mins) 分 · ×\(format(c["duration_factor"], digits: 3))",
                                  "\(mins) min · ×\(format(c["duration_factor"], digits: 3))"),
                primaryColor: deltaColor(delta)
            )
        case 4:
            let delta = signedDelta(c["incoming_aod_adjustment"])
            return CellContent(
                primary: delta ?? "—",
                detail: "AOD \(format(c["quality_aod550"], digits: 3)) · ×\(format(c["incoming_aod_illumination_factor"], digits: 3))",
                primaryColor: deltaColor(delta)
            )
        case 5:
            let delta = signedDelta(c["observer_aod_adjustment"])
            return CellContent(
                primary: delta ?? "—",
                detail: L10n.text("对比 ×\(format(c["observer_aod_contrast_factor"], digits: 3))",
                                  "Contrast ×\(format(c["observer_aod_contrast_factor"], digits: 3))"),
                primaryColor: deltaColor(delta)
            )
        default:
            let key = idx == 6 ? "material_adjustment" : "surface_weather_adjustment"
            let factor = idx == 6 ? "material_factor" : "surface_weather_factor"
            let delta = signedDelta(c[key])
            return CellContent(
                primary: delta ?? "—",
                detail: "×\(format(c[factor], digits: 3))",
                primaryColor: deltaColor(delta)
            )
        }
    }

    private var limitingFactorSummary: String? {
        let gfs = ((comparison.report("gfs")?["quality_components"] as? JSONObject)?["quality_limiting_factor"] as? String)
            .flatMap { $0.isEmpty ? nil : L10n.qualityLimit($0) }
        let ec = ((comparison.report("ec")?["quality_components"] as? JSONObject)?["quality_limiting_factor"] as? String)
            .flatMap { $0.isEmpty ? nil : L10n.qualityLimit($0) }
        switch (gfs, ec) {
        case (nil, nil): return nil
        case let (g?, e?) where g == e:
            return L10n.text("当前限制因素：\(g)", "Limiting factor: \(g)")
        case let (g?, e?):
            return L10n.text("限制因素 · GFS：\(g) · EC：\(e)", "Limiting factors · GFS: \(g) · EC: \(e)")
        case let (g?, nil):
            return L10n.text("GFS 限制因素：\(g)", "GFS limiting factor: \(g)")
        case let (nil, e?):
            return L10n.text("EC 限制因素：\(e)", "EC limiting factor: \(e)")
        }
    }

    private var expandedDetails: some View {
        let sample = comparison.report("gfs") ?? comparison.report("ec")
        let sampleComp = sample?["quality_components"] as? JSONObject ?? [:]
        let radius = valueSuffix(sampleComp["forward_field_radius_km"] ?? sample?["analysis_radius_km"], " km", digits: 0)
        let sector = valueSuffix(sampleComp["forward_sector_half_angle_deg"], "°", digits: 0, sign: "±")
        return VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 12) {
                Text(L10n.text("分析范围 \(radius) · 太阳方向扇区 \(sector)",
                               "Analysis radius \(radius) · Solar sector \(sector)"))
                    .fireSkyFont(size: 10, weight: .medium, relativeTo: .caption).foregroundStyle(.secondary)
                    .monospacedDigit()
            }
            ForEach(ForecastComparison.models, id: \.self) { model in
                if let r = comparison.report(model) {
                    let c = r["quality_components"] as? JSONObject ?? [:]
                    let src = (r["model_source"] as? String ?? model) == "ec"
                        ? "EC · " + ECReportProvenance.rows(r, text: { L10n.text($0, $1) })[0].1
                        : L10n.text("GFS 全量云场", "GFS full cloud field")
                    HStack(spacing: 8) {
                        Text(model.uppercased())
                            .fireSkyFont(size: 10, weight: .semibold).foregroundStyle(modelColor(model))
                            .frame(width: 28, alignment: .leading)
                        Text(L10n.text("原始分 \(format(c["raw_quality_index"], digits: 3)) · \(src) · 气溶胶回程 τ \(format(c["observer_return_optical_depth_mean"], digits: 3)) · T \(format(c["observer_return_transmission_mean"], digits: 3))",
                                       "Raw \(format(c["raw_quality_index"], digits: 3)) · \(src) · Aerosol return τ \(format(c["observer_return_optical_depth_mean"], digits: 3)) · T \(format(c["observer_return_transmission_mean"], digits: 3))"))
                            .fireSkyFont(size: 10, relativeTo: .caption).foregroundStyle(.secondary).monospacedDigit()
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
            }
            Text(L10n.text("几何遮挡已包含在可烧云量中，不再重复扣分；同一视线由近及远合成（低云遮挡其后中高云）。摄影焦段、Top-K、代表云与云边界不进入主评分。",
                           "Geometric occlusion is included in burnable cloud coverage; sightlines composite near-to-far. Focal length, Top-K, and cloud boundaries do not affect the main score."))
                .fireSkyFont(size: 9.5, relativeTo: .caption).foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(.top, 2)
    }

    private func signedDelta(_ value: Any?) -> String? {
        guard let raw = number(value) else { return nil }
        if abs(raw) < 0.0005 { return "0.000" }
        return String(format: "%+.3f", raw)
    }

    /// 加分为绿、扣分为红、零修正保持中性（对齐 Web 的 delta 着色）。
    private func deltaColor(_ delta: String?) -> Color {
        guard let delta, delta != "0.000" else { return Color.secondary }
        return delta.hasPrefix("-") ? Color.red : Color.green
    }

    private func valueSuffix(_ value: Any?, _ suffix: String, digits: Int, sign: String = "") -> String {
        guard let raw = number(value) else { return "—" }
        let safeDigits = Swift.min(Swift.max(digits, 0), 12)
        let clean = abs(raw) < 0.5 * pow(10.0, -Double(safeDigits)) ? 0.0 : raw
        return "\(sign)\(String(format: "%.*f", safeDigits, clean))\(suffix)"
    }
}
/// 图表悬停读数的瞬态容器。本机工具链仅含 CommandLineTools（无 Xcode），
/// 没有 SwiftUIMacros 插件，SwiftUI 宏属性（@State 等）无法参与编译；
/// @StateObject/@Published 为普通属性包装器，可正常展开。
private final class ChartHoverState: ObservableObject {
    @Published var date: Date?
    @Published var ratioDate: Date?
    @Published var aodDate: Date?
}

struct WorkComparisonCurveView: View {
    @EnvironmentObject private var store: Store
    let comparison: ForecastComparison
    let timezone: String
    /// 悬停时刻（原生图形规范：图表需可读 tooltip）；仅在指针悬停期间生效。
    @StateObject private var hover = ChartHoverState()

    var body: some View {
        let points = comparison.curve(timezone: timezone)
        let ratios = comparison.ratioCurve(timezone: timezone)
        let aod = comparison.aodCurve(timezone: timezone)
        let peak = points.max { $0.quality < $1.quality }
        let selectedDate = Self.time(points, matching: store.pointSelectedTime)
        return VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .firstTextBaseline) {
                Text(L10n.text("霞光质量与大气趋势", "Glow Quality & Atmospheric Trends"))
                    .font(.system(size: 12.5, weight: .semibold))
                Text(L10n.text("GFS 实线 · EC 虚线 · 有效太阳窗内绘制", "GFS solid · EC dashed · plotted in solar window"))
                    .font(.system(size: 9)).foregroundStyle(.secondary)
                Spacer()
                HStack(spacing: 10) {
                    lineSwatch("GFS", warm, dashed: false)
                    lineSwatch("EC", coolAccent, dashed: true)
                }.font(.system(size: 10)).foregroundStyle(.secondary)
            }
            summaryChips(points: points, peak: peak, aod: aod)
            qualityChart(points: points, selectedDate: selectedDate)
            ratioChart(ratios)
            aodChart(aod)
            timelineStrip(peakLocal: peak?.local)
        }.padding(11).workSurface()
    }

    private func summaryChips(points: [ForecastCurvePoint], peak: ForecastCurvePoint?, aod: [ForecastCurvePoint]) -> some View {
        let aodValues = aod.map(\.quality)
        let modelValidityText: String = {
            let parts: [String] = ForecastComparison.models.compactMap { m in
                let steps = comparison.report(m)?["steps"] as? [JSONObject] ?? []
                guard !steps.isEmpty else { return nil }
                let validCount = steps.filter(ForecastComparison.isStepValid).count
                return "\(m.uppercased()) \(validCount)/\(steps.count)"
            }
            return parts.isEmpty ? "—" : parts.joined(separator: " · ")
        }()
        return HStack(spacing: 14) {
            summaryChip(L10n.text("峰值质量", "Peak quality"),
                        peak.map { String(format: "%.3f / 2.5", $0.quality) } ?? "—")
            summaryChip(L10n.text("峰值时刻", "Peak time"),
                        peak.map { ObservationDate.timeLabel($0.time, timezone: timezone) } ?? "—")
            summaryChip(L10n.text("有效时次", "Valid steps"), modelValidityText)
            summaryChip(L10n.text("AOD 550 范围", "AOD 550 range"),
                        aodValues.isEmpty ? "—" : String(format: "%.3f–%.3f", aodValues.min() ?? 0, aodValues.max() ?? 0))
        }
    }

    private func summaryChip(_ title: String, _ value: String) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(title).font(.system(size: 10)).foregroundStyle(.secondary)
            Text(value).font(.system(size: 11, weight: .medium)).monospacedDigit().lineLimit(1)
        }.help(title)
    }

    private func lineSwatch(_ title: String, _ color: Color, dashed: Bool) -> some View {
        HStack(spacing: 5) {
            Rectangle()
                .fill(dashed ? Color.clear : color)
                .frame(width: 14, height: 2)
                .overlay {
                    Rectangle().stroke(color, style: StrokeStyle(lineWidth: 1.6, dash: dashed ? [4, 3] : []))
                        .opacity(dashed ? 1 : 0)
                }
            Text(title)
        }
    }

    /// 距悬停时刻最近的有效曲线点集合（同一时刻同时返回 GFS 与 EC）。
    private static func hoveredPoints(_ points: [ForecastCurvePoint], near date: Date) -> [ForecastCurvePoint] {
        var nearestTime: Date?
        var bestDelta = Double.infinity
        for point in points {
            let delta = abs(point.time.timeIntervalSince(date))
            if delta < bestDelta {
                bestDelta = delta
                nearestTime = point.time
            }
        }
        guard let anchor = nearestTime else { return [] }
        return points
            .filter { abs($0.time.timeIntervalSince(anchor)) <= 1.0 }
            .sorted { ($0.model == "gfs" ? 0 : 1) < ($1.model == "gfs" ? 0 : 1) }
    }

    private static func hoveredRatios(_ ratios: [ForecastRatioPoint], near date: Date) -> [ForecastRatioPoint] {
        var nearestTime: Date?
        var bestDelta = Double.infinity
        for point in ratios {
            let delta = abs(point.time.timeIntervalSince(date))
            if delta < bestDelta {
                bestDelta = delta
                nearestTime = point.time
            }
        }
        guard let anchor = nearestTime else { return [] }
        let kindOrder = ["coverage": 0, "ratio": 1, "transmission": 2]
        return ratios
            .filter { abs($0.time.timeIntervalSince(anchor)) <= 1.0 }
            .sorted {
                let m0 = $0.model == "gfs" ? 0 : 1
                let m1 = $1.model == "gfs" ? 0 : 1
                if m0 != m1 { return m0 < m1 }
                return (kindOrder[$0.kind] ?? 3) < (kindOrder[$1.kind] ?? 3)
            }
    }

    @ChartContentBuilder
    private func seriesMarks(_ points: [ForecastCurvePoint]) -> some ChartContent {
        ForEach(points) { point in
            LineMark(x: .value("时间", point.time), y: .value("质量指数", point.quality),
                     series: .value("曲线", point.series))
                .foregroundStyle(modelColor(point.model))
                .lineStyle(StrokeStyle(lineWidth: 2, dash: point.model == "ec" ? [4, 3] : []))
            PointMark(x: .value("时间", point.time), y: .value("质量指数", point.quality))
                .foregroundStyle(modelColor(point.model)).symbolSize(8)
        }
    }

    @ChartContentBuilder
    private func bestMarks(_ points: [ForecastCurvePoint]) -> some ChartContent {
        ForEach(ForecastComparison.models, id: \.self) { model in
            if let best = bestPoint(model, in: points) {
                PointMark(x: .value("时间", best.time), y: .value("质量指数", best.quality))
                    .symbol(.diamond).symbolSize(46)
                    .foregroundStyle(modelColor(model))
                    .accessibilityLabel("\(model.uppercased()) \(L10n.t("最佳时刻")) \(ObservationDate.timeLabel(best.time, timezone: timezone))，\(L10n.t("质量")) \(String(format: "%.3f", best.quality))")
            }
        }
    }

    @ChartContentBuilder
    private func hoverMarks(_ points: [ForecastCurvePoint]) -> some ChartContent {
        if let hoverDate = hover.date {
            let hovered = Self.hoveredPoints(points, near: hoverDate)
            if let anchor = hovered.first {
                let topPoint = hovered.max { $0.quality < $1.quality } ?? anchor
                RuleMark(x: .value("悬停时刻", anchor.time))
                    .foregroundStyle(Color.secondary.opacity(0.35))
                    .lineStyle(StrokeStyle(lineWidth: 1))
                ForEach(hovered) { point in
                    PointMark(x: .value("时间", point.time), y: .value("质量指数", point.quality))
                        .symbol(.circle).symbolSize(30)
                        .foregroundStyle(modelColor(point.model))
                }
                PointMark(x: .value("时间", topPoint.time), y: .value("质量指数", topPoint.quality))
                    .symbolSize(0)
                    .annotation(position: .top, spacing: 6) {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(ObservationDate.timeLabel(anchor.time, timezone: timezone))
                                .font(.system(size: 9.5, weight: .semibold)).monospacedDigit()
                            ForEach(hovered) { point in
                                HStack(spacing: 4) {
                                    Circle().fill(modelColor(point.model)).frame(width: 5, height: 5)
                                    Text("\(point.model.uppercased()) \(String(format: "%.3f", point.quality))")
                                        .font(.system(size: 9.5)).monospacedDigit()
                                }
                            }
                        }
                        .padding(.horizontal, 6).padding(.vertical, 4)
                        .fireSkySurface(role: .overlay, cornerRadius: 5)
                        .accessibilityHidden(true)
                    }
            }
        }
    }

    private func qualityChart(points: [ForecastCurvePoint], selectedDate: Date?) -> some View {
        Chart {
            seriesMarks(points)
            bestMarks(points)
            if let selectedDate {
                RuleMark(x: .value("选中时刻", selectedDate))
                    .foregroundStyle(Color.secondary.opacity(0.55))
                    .lineStyle(StrokeStyle(lineWidth: 1, dash: [3, 3]))
                    .accessibilityLabel(L10n.text("选中时刻", "Selected time"))
            }
            hoverMarks(points)
        }
        .chartYScale(domain: 0...2.5)
        .chartYAxis {
            AxisMarks(position: .leading, values: [0, 1.25, 2.5]) { value in
                AxisGridLine(stroke: StrokeStyle(lineWidth: 0.5, dash: [3, 3]))
                AxisValueLabel {
                    if let number = value.as(Double.self) {
                        Text(number.formatted(.number.precision(.fractionLength(0...2))))
                    }
                }
            }
        }
        .chartXAxis {
            AxisMarks(values: .automatic(desiredCount: 5)) { value in
                AxisGridLine()
                AxisValueLabel {
                    if let date = value.as(Date.self) { Text(ObservationDate.timeLabel(date, timezone: timezone)) }
                }
            }
        }
        .chartYAxisLabel(L10n.text("质量指数 · 0–2.5", "Quality · 0–2.5"))
        .frame(height: 164)
        .overlay {
            if points.isEmpty {
                Text(comparison.result == nil ? L10n.t("等待预测") : L10n.text("暂无质量曲线", "No quality curve"))
                    .font(.system(size: 10)).foregroundStyle(.secondary)
            }
        }
        .accessibilityLabel(L10n.text("逐时质量趋势，GFS 实线，EC 虚线，菱形为各模式最佳时刻，竖虚线为选中时刻",
                                     "Hourly quality trend: GFS solid, EC dashed, diamonds mark best times, dashed line marks selection"))
        .chartOverlay { proxy in
            Rectangle().fill(Color.clear).contentShape(Rectangle())
                .onContinuousHover { phase in
                    switch phase {
                    case .active(let location):
                        hover.date = proxy.value(atX: location.x, as: Date.self)
                    case .ended:
                        hover.date = nil
                    @unknown default:
                        hover.date = nil
                    }
                }
        }
    }

    @ChartContentBuilder
    private func ratioHoverMarks(_ ratios: [ForecastRatioPoint]) -> some ChartContent {
        if let hoverDate = hover.ratioDate {
            let hovered = Self.hoveredRatios(ratios, near: hoverDate)
            if let anchor = hovered.first {
                let topPoint = hovered.max { $0.value < $1.value } ?? anchor
                RuleMark(x: .value("悬停时刻", anchor.time))
                    .foregroundStyle(Color.secondary.opacity(0.35))
                    .lineStyle(StrokeStyle(lineWidth: 1))
                ForEach(hovered) { point in
                    PointMark(x: .value("时间", point.time), y: .value("条件占比", point.value))
                        .symbol(.circle).symbolSize(24)
                        .foregroundStyle(ratioSeriesColor(point.kind))
                }
                PointMark(x: .value("时间", topPoint.time), y: .value("条件占比", topPoint.value))
                    .symbolSize(0)
                    .annotation(position: .top, spacing: 5) {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(ObservationDate.timeLabel(anchor.time, timezone: timezone))
                                .font(.system(size: 9.5, weight: .semibold)).monospacedDigit()
                            ForEach(hovered) { point in
                                HStack(spacing: 4) {
                                    Circle().fill(ratioSeriesColor(point.kind)).frame(width: 5, height: 5)
                                    Text("\(point.model.uppercased()) \(L10n.t(ratioSeriesLabel(point.kind))) \(Int((point.value * 100).rounded()))%")
                                        .font(.system(size: 9)).monospacedDigit()
                                }
                            }
                        }
                        .padding(.horizontal, 6).padding(.vertical, 4)
                        .fireSkySurface(role: .overlay, cornerRadius: 5)
                        .accessibilityHidden(true)
                    }
            }
        }
    }

    /// 0–100% aligned sub-plot for the three ratio series (plan: 右轴或对齐小图).
    private func ratioChart(_ ratios: [ForecastRatioPoint]) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 12) {
                ForEach(["coverage", "ratio", "transmission"], id: \.self) { kind in
                    HStack(spacing: 5) {
                        Rectangle().fill(ratioSeriesColor(kind)).frame(width: 12, height: 2.5)
                        Text(L10n.t(ratioSeriesLabel(kind)))
                    }.font(.system(size: 9.5)).foregroundStyle(.secondary)
                }
                Spacer()
                Text(L10n.text("EC 为虚线", "EC dashed")).font(.system(size: 9.5)).foregroundStyle(.tertiary)
            }
            Chart {
                ForEach(ratios) { point in
                    LineMark(x: .value("时间", point.time), y: .value("条件占比", point.value),
                             series: .value("曲线", point.series))
                        .foregroundStyle(ratioSeriesColor(point.kind))
                        .lineStyle(StrokeStyle(lineWidth: 1.8, dash: point.model == "ec" ? [4, 3] : []))
                }
                ratioHoverMarks(ratios)
            }
            .accessibilityLabel(L10n.text("覆盖率、照明与透过率趋势，共 \(ratios.count) 个采样点；EC 为虚线。",
                                         "Coverage, burn ratio and transmission trends, \(ratios.count) samples; EC dashed."))
            .chartYScale(domain: 0...1)
            .chartYAxis {
                AxisMarks(position: .trailing, values: [0, 0.5, 1]) { value in
                    AxisGridLine(stroke: StrokeStyle(lineWidth: 0.5, dash: [3, 3]))
                    AxisValueLabel {
                        if let number = value.as(Double.self) {
                            Text("\(Int((number * 100).rounded()))%")
                        }
                    }
                }
            }
            .chartXAxis {
                AxisMarks(values: .automatic(desiredCount: 5)) { value in
                    AxisGridLine()
                    AxisValueLabel {
                        if let date = value.as(Date.self) { Text(ObservationDate.timeLabel(date, timezone: timezone)) }
                    }
                }
            }
            .chartYAxisLabel(L10n.text("条件占比 · 0–100%", "Ratio · 0–100%"))
            .frame(height: 128)
            .overlay {
                if ratios.isEmpty {
                    Text(L10n.text("暂无 0–100% 比例序列", "No 0–100% ratio series"))
                        .font(.system(size: 10)).foregroundStyle(.secondary)
                }
            }
            .chartOverlay { proxy in
                Rectangle().fill(Color.clear).contentShape(Rectangle())
                    .onContinuousHover { phase in
                        switch phase {
                        case .active(let location):
                            hover.ratioDate = proxy.value(atX: location.x, as: Date.self)
                        case .ended:
                            hover.ratioDate = nil
                        @unknown default:
                            hover.ratioDate = nil
                        }
                    }
            }
            .accessibilityLabel(L10n.text("可烧云占比、可烧比例与气溶胶回程透过率趋势，占比轴固定 0 到 100%",
                                         "Burnable cloud coverage, burnable ratio, and aerosol return transmission trends (0–100%)"))
        }
    }

    @ChartContentBuilder
    private func aodHoverMarks(_ aod: [ForecastCurvePoint]) -> some ChartContent {
        if let hoverDate = hover.aodDate {
            let hovered = Self.hoveredPoints(aod, near: hoverDate)
            if let anchor = hovered.first {
                let topPoint = hovered.max { $0.quality < $1.quality } ?? anchor
                RuleMark(x: .value("悬停时刻", anchor.time))
                    .foregroundStyle(Color.secondary.opacity(0.35))
                    .lineStyle(StrokeStyle(lineWidth: 1))
                ForEach(hovered) { point in
                    PointMark(x: .value("时间", point.time), y: .value("AOD 550", point.quality))
                        .symbol(.circle).symbolSize(24)
                        .foregroundStyle(modelColor(point.model))
                }
                PointMark(x: .value("时间", topPoint.time), y: .value("AOD 550", topPoint.quality))
                    .symbolSize(0)
                    .annotation(position: .top, spacing: 5) {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(ObservationDate.timeLabel(anchor.time, timezone: timezone))
                                .font(.system(size: 9.5, weight: .semibold)).monospacedDigit()
                            ForEach(hovered) { point in
                                HStack(spacing: 4) {
                                    Circle().fill(modelColor(point.model)).frame(width: 5, height: 5)
                                    Text("\(point.model.uppercased()) \(String(format: "%.3f", point.quality))")
                                        .font(.system(size: 9.5)).monospacedDigit()
                                }
                            }
                        }
                        .padding(.horizontal, 6).padding(.vertical, 4)
                        .fireSkySurface(role: .overlay, cornerRadius: 5)
                        .accessibilityHidden(true)
                    }
            }
        }
    }

    private func aodChart(_ aod: [ForecastCurvePoint]) -> some View {
        let values = aod.map(\.quality)
        let times = aod.map(\.time)
        let domain = Self.aodDomain(aod)
        return VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .firstTextBaseline) {
                Text(L10n.text("AOD 550 趋势", "AOD 550 Trend")).font(.system(size: 11, weight: .semibold))
                Text(values.isEmpty ? L10n.text("暂无可用 AOD550 时序", "No AOD 550 time series")
                     : L10n.text(String(format: "范围 %.3f–%.3f · 来源 %@", values.min() ?? 0, values.max() ?? 0, comparison.aod.source),
                                 String(format: "Range %.3f–%.3f · Source %@", values.min() ?? 0, values.max() ?? 0, comparison.aod.source)))
                    .font(.system(size: 9.5)).foregroundStyle(.secondary)
                Spacer()
                if let first = times.min(), let last = times.max() {
                    Text(L10n.text("时次", "Steps") + " \(ObservationDate.timeLabel(first, timezone: timezone))–\(ObservationDate.timeLabel(last, timezone: timezone))")
                        .font(.system(size: 9.5)).foregroundStyle(.secondary).monospacedDigit()
                }
            }
            Chart {
                ForEach(aod) { point in
                    LineMark(x: .value("时间", point.time), y: .value("AOD 550", point.quality),
                             series: .value("曲线", point.series))
                        .foregroundStyle(modelColor(point.model))
                        .lineStyle(StrokeStyle(lineWidth: 1.8, dash: point.model == "ec" ? [4, 3] : []))
                    PointMark(x: .value("时间", point.time), y: .value("AOD 550", point.quality))
                        .foregroundStyle(modelColor(point.model)).symbolSize(6)
                }
                aodHoverMarks(aod)
            }
            .chartYScale(domain: domain)
            .chartXAxis {
                AxisMarks(values: .automatic(desiredCount: 4)) { value in
                    AxisGridLine()
                    AxisValueLabel {
                        if let date = value.as(Date.self) { Text(ObservationDate.timeLabel(date, timezone: timezone)) }
                    }
                }
            }
            .chartYAxisLabel("AOD 550")
            .frame(height: 118)
            .overlay {
                if aod.isEmpty {
                    Text(comparison.result == nil ? L10n.t("等待预测") : L10n.text("暂无可用 AOD550 时序", "No AOD 550 time series"))
                        .font(.system(size: 10)).foregroundStyle(.secondary)
                }
            }
            .chartOverlay { proxy in
                Rectangle().fill(Color.clear).contentShape(Rectangle())
                    .onContinuousHover { phase in
                        switch phase {
                        case .active(let location):
                            hover.aodDate = proxy.value(atX: location.x, as: Date.self)
                        case .ended:
                            hover.aodDate = nil
                        @unknown default:
                            hover.aodDate = nil
                        }
                    }
            }
            .accessibilityLabel(L10n.text("AOD 550 逐时趋势，自适应取值范围，缺测时段断线",
                                         "Hourly AOD 550 trend, adaptive scale, breaks on missing data"))
        }
    }

    /// Event timeline strip; selecting a bar updates the shared local selection only
    /// (never the map). Keyboard focusable buttons with VoiceOver labels.
    private func timelineStrip(peakLocal: String?) -> some View {
        let steps = comparison.report(store.selectedModel)?["steps"] as? [JSONObject] ?? []
        let validSteps = steps.filter(ForecastComparison.isStepValid)
        return VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .firstTextBaseline) {
                Text(L10n.text("事件时间轴（\(store.selectedModel.uppercased())）",
                               "Event Timeline (\(store.selectedModel.uppercased()))"))
                    .font(.system(size: 11, weight: .semibold))
                Text(L10n.text("点击选择时刻；选中态不驱动地图", "Click to select step; does not move map"))
                    .font(.system(size: 9.5)).foregroundStyle(.secondary)
                Spacer()
                Text(L10n.text("深色为峰值 · 高亮为当前", "Darker = peak · Highlight = selected"))
                    .font(.system(size: 9.5)).foregroundStyle(.tertiary)
            }
            if steps.isEmpty {
                Text(comparison.result == nil ? L10n.t("等待预测") : L10n.text("暂无时次", "No steps"))
                    .font(.system(size: 10)).foregroundStyle(.secondary)
            } else {
                HStack(alignment: .bottom, spacing: 3) {
                    ForEach(Array(steps.enumerated()), id: \.offset) { _, step in
                        let valid = ForecastComparison.isStepValid(step)
                        let local = step["valid_time_local"] as? String ?? ""
                        if valid {
                            let selected = store.pointSelectedTime == local
                            let isPeak = !local.isEmpty && local == peakLocal
                            Button {
                                store.pointSelectedTime = local
                            } label: {
                                RoundedRectangle(cornerRadius: 2)
                                    .fill(selected ? warm : isPeak ? warm.opacity(0.62) : Color.secondary.opacity(0.32))
                                    .frame(height: selected ? 18 : 10)
                            }.buttonStyle(.plain)
                                .accessibilityLabel(L10n.text("查看 \(timeLabel(local))，质量 \(format(step["instant_quality_index"], digits: 3))",
                                                              "Inspect \(timeLabel(local)), quality \(format(step["instant_quality_index"], digits: 3))"))
                                .accessibilityAddTraits(selected ? .isSelected : [])
                                .help("\(timeLabel(local))\(isPeak ? L10n.text(" · 峰值", " · Peak") : "")")
                        } else {
                            RoundedRectangle(cornerRadius: 2)
                                .stroke(Color.secondary.opacity(0.4), style: StrokeStyle(lineWidth: 1, dash: [2, 2]))
                                .frame(height: 10)
                                .accessibilityHidden(true)
                                .help(L10n.t("外推窗外/未判断"))
                        }
                    }
                }
                if let first = validSteps.first?["valid_time_local"] as? String,
                   let last = validSteps.last?["valid_time_local"] as? String {
                    HStack {
                        Text(timeLabel(first)).monospacedDigit()
                        Spacer()
                        Text(timeLabel(last)).monospacedDigit()
                    }.font(.system(size: 9.5)).foregroundStyle(.secondary)
                }
            }
        }
    }

    private func bestPoint(_ model: String, in points: [ForecastCurvePoint]) -> ForecastCurvePoint? {
        guard let best = comparison.report(model)?["best_time_local"] as? String, !best.isEmpty else { return nil }
        return points.first { $0.model == model && $0.local == best }
    }

    private static func time(_ points: [ForecastCurvePoint], matching local: String?) -> Date? {
        guard let local, !local.isEmpty else { return nil }
        return points.first { $0.local == local }?.time
    }

    private static func aodDomain(_ points: [ForecastCurvePoint]) -> ClosedRange<Double> {
        let values = points.map(\.quality)
        guard let low = values.min(), let high = values.max() else { return 0...1 }
        let padding = Swift.max(0.05, (high - low) * 0.25)
        let minLow = Swift.max(0, low - padding)
        return minLow...Swift.max(minLow + 0.1, high + padding)
    }
}

private final class LedgerFilterState: ObservableObject {
    @Published var showInvalid = false
}

struct WorkLedgerView: View {
    @EnvironmentObject private var store: Store
    @StateObject private var filter = LedgerFilterState()
    let report: JSONObject?
    let bestTime: String?
    @Binding var selectedTime: String?
    private var allSteps: [JSONObject] { report?["steps"] as? [JSONObject] ?? [] }
    private var visibleSteps: [JSONObject] {
        filter.showInvalid ? allSteps : allSteps.filter(ForecastComparison.isStepValid)
    }
    private var hiddenInvalidCount: Int {
        allSteps.filter { !ForecastComparison.isStepValid($0) }.count
    }
    var body: some View {
        VStack(spacing: 0) {
            if report == nil {
                Text(L10n.t("等待预测")).foregroundStyle(.secondary).padding(40)
                    .frame(maxWidth: .infinity)
            } else if visibleSteps.isEmpty {
                Text(L10n.text("当前时段内没有有效判断时次。", "No valid evaluated time steps in this window."))
                    .font(.callout).foregroundStyle(.secondary).padding(28)
                    .frame(maxWidth: .infinity)
            } else {
                HStack(alignment: .top, spacing: 0) {
                    VStack(spacing: 0) {
                        pinnedTimeHeader
                        Divider()
                        ForEach(Array(visibleSteps.enumerated()), id: \.offset) { _, item in
                            pinnedTimeRow(item)
                            Divider().opacity(0.5)
                        }
                    }
                    .frame(width: 98, alignment: .leading)

                    Divider()

                    ScrollView(.horizontal, showsIndicators: true) {
                        VStack(spacing: 0) {
                            header
                            Divider()
                            ForEach(Array(visibleSteps.enumerated()), id: \.offset) { _, item in
                                row(item)
                                Divider().opacity(0.5)
                            }
                        }
                        .frame(minWidth: 1196, alignment: .leading)
                    }
                }
            }
            Divider().opacity(0.45)
            HStack(spacing: 10) {
                Text(L10n.text("云底–云顶为海拔 ASL 口径，「云层 AGL」为离地口径；— 表示缺测，默认仅展示有效判断时次；点击行仅切换本地选中时刻，不驱动地图。",
                               "Cloud base–top uses ASL; Layer AGL is above ground. — means missing; only evaluated steps shown by default; clicking selects a time step locally."))
                    .font(.system(size: 9.5)).foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 8)
                if hiddenInvalidCount > 0 {
                    Button {
                        filter.showInvalid.toggle()
                    } label: {
                        Label(
                            filter.showInvalid
                                ? L10n.text("隐藏 \(hiddenInvalidCount) 个未判断时次", "Hide \(hiddenInvalidCount) unevaluated")
                                : L10n.text("显示 \(hiddenInvalidCount) 个未判断时次", "Show \(hiddenInvalidCount) unevaluated"),
                            systemImage: filter.showInvalid ? "eye.slash" : "eye"
                        )
                        .font(.system(size: 10, weight: .medium))
                    }
                    .buttonStyle(.borderless)
                }
            }
            .padding(.horizontal, 14).padding(.vertical, 8)
        }
        .workSurface()
    }

    private var pinnedTimeHeader: some View {
        Text(L10n.t("时间"))
            .font(.system(size: 10, weight: .semibold))
            .foregroundStyle(.secondary)
            .frame(width: 78, height: 14, alignment: .leading)
            .padding(.horizontal, 10)
            .padding(.vertical, 8)
    }

    private func pinnedTimeRow(_ item: JSONObject) -> some View {
        let valid = ForecastComparison.isStepValid(item)
        let local = item["valid_time_local"] as? String ?? ""
        let selected = !local.isEmpty && selectedTime == local
        let isBest = !local.isEmpty && local == bestTime
        return Button {
            guard valid, !local.isEmpty else { return }
            selectedTime = local
        } label: {
            HStack(spacing: 4) {
                Text(timeLabel(local)).lineLimit(1)
                if isBest {
                    Image(systemName: "star.fill")
                        .font(.system(size: 9))
                        .foregroundStyle(warm)
                }
            }
            .font(.system(size: 11))
            .monospacedDigit()
            .frame(width: 78, height: 16, alignment: .leading)
            .padding(.vertical, 7)
            .padding(.horizontal, 10)
            .contentShape(Rectangle())
            .background(selected ? warm.opacity(0.10) : Color.clear)
        }
        .buttonStyle(.plain)
        .disabled(!valid || local.isEmpty)
        .accessibilityHidden(true)
    }

    private var header: some View {
        HStack(spacing: 0) {
            Text(L10n.t("质量")).frame(width: 68, alignment: .leading)
            Text(L10n.t("档位")).frame(width: 92, alignment: .leading)
            Text(L10n.t("可烧")).frame(width: 52, alignment: .leading)
            Text(L10n.t("可烧云量")).frame(width: 84, alignment: .leading)
            Text(L10n.t("主导压力族")).frame(width: 96, alignment: .leading)
            Text(L10n.t("云底–云顶 ASL")).frame(width: 120, alignment: .leading)
            Text(L10n.t("云层 AGL")).frame(width: 112, alignment: .leading)
            Text(L10n.t("亮度颜色")).frame(width: 68, alignment: .leading)
            Text(L10n.t("可烧比例")).frame(width: 68, alignment: .leading)
            Text(L10n.t("气溶胶回程 T")).frame(width: 76, alignment: .leading)
                .help(L10n.text("仅气溶胶消光；云遮挡已计入可见云量和可烧云量", "Aerosol extinction only; cloud occlusion is included in visible and burnable cloud coverage"))
            Text(L10n.t("入射阻挡")).frame(width: 72, alignment: .leading)
            Text("AOD 550").frame(width: 72, alignment: .leading)
            Text(L10n.t("太阳仰角")).frame(width: 78, alignment: .leading)
            Text(L10n.t("场景")).frame(width: 138, alignment: .leading)
        }
        .font(.system(size: 10, weight: .semibold))
        .foregroundStyle(.secondary)
        .frame(height: 14)
        .padding(.horizontal, 10)
        .padding(.vertical, 8)
    }

    private func row(_ item: JSONObject) -> some View {
        let valid = ForecastComparison.isStepValid(item)
        let burnable = strictBool(item["physically_burnable"])
        let base = item["dominant_burnable_cloud_base_agl_mean_m"]
        let top = item["dominant_burnable_cloud_top_agl_mean_m"]
        let baseASL = item["dominant_burnable_cloud_base_asl_mean_m"]
        let topASL = item["dominant_burnable_cloud_top_asl_mean_m"]
        let local = item["valid_time_local"] as? String ?? ""
        let selected = !local.isEmpty && selectedTime == local
        let isBest = !local.isEmpty && local == bestTime
        return Button {
            guard valid, !local.isEmpty else { return }
            selectedTime = local
        } label: {
            HStack(spacing: 0) {
                Text(valid ? format(item["instant_quality_index"], digits: 3) : "—")
                    .frame(width: 68, alignment: .leading)
                Text(valid ? L10n.qualityLevel(item["instant_quality_level"] as? String ?? "—") : L10n.t("外推窗外/未判断"))
                    .frame(width: 92, alignment: .leading)
                    .lineLimit(1)
                    .foregroundStyle(valid ? Color.primary : Color.secondary)
                Image(systemName: !valid || burnable == nil ? "minus"
                      : burnable == true ? "checkmark" : "xmark")
                    .foregroundStyle(!valid || burnable == nil ? Color.secondary : burnable == true ? coolAccent : Color.orange)
                    .frame(width: 52, alignment: .leading)
                    .accessibilityLabel(!valid ? L10n.t("缺测") : burnable == true ? L10n.t("可烧") : burnable == false ? L10n.text("不可烧", "Not burnable") : L10n.text("未提供", "Not provided"))
                Text(valid ? percent(item["burnable_cloud_coverage"]) : "—")
                    .frame(width: 84, alignment: .leading)
                Text(valid ? L10n.t(familyLabel(item["dominant_burnable_pressure_family"])) : "—")
                    .frame(width: 96, alignment: .leading)
                    .lineLimit(1)
                    .foregroundStyle(item["dominant_burnable_pressure_family"] == nil ? Color.secondary : Color.primary)
                Text(valid ? aslRangeLabel(base: baseASL, top: topASL) : "—")
                    .frame(width: 120, alignment: .leading)
                Text(valid ? cloudLayerLabel(base: base, top: top) : "—")
                    .frame(width: 112, alignment: .leading)
                Text(valid ? ratioText(item["brightness_color"]) : "—")
                    .frame(width: 68, alignment: .leading)
                Text(valid ? ratioText(item["forward_burnable_cloud_ratio"]) : "—")
                    .frame(width: 68, alignment: .leading)
                Text(valid ? ratioText(item["observer_return_transmission"]) : "—")
                    .frame(width: 76, alignment: .leading)
                Text(valid ? ratioText(item["solar_incoming_block_risk"]) : "—")
                    .frame(width: 72, alignment: .leading)
                Text(valid ? format(item["quality_aod550"], digits: 2) : "—")
                    .frame(width: 72, alignment: .leading)
                Text(valid ? format(item["solar_elevation_deg"], digits: 1) : "—")
                    .frame(width: 78, alignment: .leading)
                Text(valid ? sceneLabel(item["selected_regime"]) : "—")
                    .frame(width: 138, alignment: .leading)
                    .lineLimit(1)
            }
            .font(.system(size: 11))
            .monospacedDigit()
            .frame(height: 16)
            .padding(.vertical, 7)
            .padding(.horizontal, 10)
            .contentShape(Rectangle())
            .background(selected ? warm.opacity(0.10) : Color.clear)
        }
        .buttonStyle(.plain)
        .disabled(!valid || local.isEmpty)
        .accessibilityLabel(valid ? L10n.text("时次 \(timeLabel(local))，质量 \(format(item["instant_quality_index"], digits: 3))\(isBest ? "，最佳时刻" : "")",
                                              "Step \(timeLabel(local)), quality \(format(item["instant_quality_index"], digits: 3))\(isBest ? ", best time" : "")")
                            : L10n.text("缺测时次", "Missing step"))
        .accessibilityAddTraits(selected ? .isSelected : [])
    }

    /// ASL datum column, matching the Web「加权云底–云顶」column (km ASL).
    private func aslRangeLabel(base: Any?, top: Any?) -> String {
        guard let baseVal = number(base), let topVal = number(top),
              topVal >= baseVal else { return "—" }
        return String(format: "%.1f–%.1f km", baseVal / 1000, topVal / 1000)
    }

    private func cloudLayerLabel(base: Any?, top: Any?) -> String {
        guard let baseVal = number(base), let topVal = number(top),
              baseVal >= -10_000, topVal <= 100_000, topVal >= baseVal else { return "—" }
        return String(format: "%.0f–%.0f m", baseVal.rounded(), topVal.rounded())
    }
}

private struct WorkProfileTabView: View {
    let report: JSONObject?
    @EnvironmentObject private var store: Store

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            if let report {
                let section = report["cross_section"] as? JSONObject
                let source = report["profile_source"] as? JSONObject
                let sourceAvailable = strictBool(source?["available"]) == true
                let model = source?["model_source"] as? String ?? store.selectedModel
                HStack(alignment: .center, spacing: 8) {
                    Text(L10n.t("太阳方向大气剖面"))
                        .fireSkyFont(size: 12.5, weight: .semibold)
                    Spacer(minLength: 8)
                    if sourceAvailable {
                        Button {
                            store.queryPointProfile()
                        } label: {
                            Label(L10n.t("刷新冻结剖面"), systemImage: "waveform.path.ecg")
                                .fireSkyFont(size: 10.5, weight: .medium, relativeTo: .caption)
                        }
                        .buttonStyle(.borderless)
                        .disabled(store.busy)
                        .help(L10n.text("从已发布结果的冻结源重新读取太阳方向剖面", "Reload solar-path cross section from the frozen source"))
                    }
                }
                WorkCrossSectionView(
                    section: section,
                    genusProxy: report["cloud_genus_proxy"] as? JSONObject
                )
                if sourceAvailable && ((store.frozenProfileModel == model && store.frozenProfileState != "idle") || section == nil) {
                    FrozenProfileView(model: model) { store.queryPointProfile() }
                }
            } else {
                Text(L10n.t("等待预测"))
                    .foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity, minHeight: 160)
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .workSurface()
    }
}

struct WorkDiagnosticView: View {
    let report: JSONObject?
    let profile: Bool
    var waiting = L10n.t("等待预测")
    @EnvironmentObject private var store: Store
    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text(profile ? L10n.text("太阳方向大气剖面", "Solar-Path Atmospheric Profile") : L10n.t("诊断与时间窗"))
                .font(.system(size: 13, weight: .semibold))
            if let report {
                if !profile {
                    Text(summaryText(report))
                        .textSelection(.enabled)
                        .fixedSize(horizontal: false, vertical: true)
                }
                if profile {
                    WorkCrossSectionView(
                        section: report["cross_section"] as? JSONObject,
                        genusProxy: report["cloud_genus_proxy"] as? JSONObject
                    )
                    if let source = report["profile_source"] as? JSONObject,
                       strictBool(source["available"]) == true {
                        let model = source["model_source"] as? String ?? "gfs"
                        Button(L10n.text("读取冻结剖面", "Load Frozen Profile"), systemImage: "waveform.path.ecg") {
                            store.queryPointProfile()
                        }
                        .disabled(store.busy)
                        .help(L10n.text("从已发布结果的冻结源读取太阳方向剖面", "Read solar-path cross section from the frozen source"))
                        FrozenProfileView(model: model) { store.queryPointProfile() }
                    }
                }
                WorkDiagnosticGroup(title: L10n.text("运行与时间", "Run & Timing")) {
                    diagnosticRow(L10n.text("预测周期", "Forecast cycle"), report["cycle_time_utc"])
                    diagnosticRow(L10n.text("本地锚点", "Local anchor"), report["anchor_local"])
                    if let golden = lightWindowRange(report, "golden_hour") {
                        diagnosticRow(L10n.text("金色时刻", "Golden Hour"), golden)
                    }
                    if let blue = lightWindowRange(report, "blue_hour") {
                        diagnosticRow(L10n.text("蓝调时刻", "Blue Hour"), blue)
                    }
                    diagnosticRow(L10n.t("时区"), report["timezone_name"])
                    diagnosticRow(L10n.text("模式", "Mode"), report["forecast_mode"])
                    diagnosticRow(L10n.text("计算后端", "Compute backend"), report["compute_backend"])
                    diagnosticRow(L10n.text("分析半径", "Analysis radius"), report["analysis_radius_km"], suffix: " km")
                    diagnosticRow(L10n.text("选中场景", "Selected regime"), sceneLabel(report["selected_regime"]))
                    diagnosticRow(L10n.t("持续时长"), report["duration_minutes"], digits: 0, suffix: L10n.text(" 分钟", " min"))
                    diagnosticRow(L10n.text("跨模式分歧", "Cross-model divergence"),
                                  L10n.text("当前后端未计算，GFS/EC 请并列比较", "Not computed by backend; compare GFS/EC side by side"))
                }
                if let cache = report["cache"] as? JSONObject {
                    WorkDiagnosticGroup(title: L10n.text("缓存状态", "Cache Status")) {
                        diagnosticRow(L10n.text("状态", "Status"), cache["status"])
                        diagnosticRow(L10n.text("生成时间（UTC）", "Generated (UTC)"), cache["generated_at_utc"])
                    }
                }
                WorkDiagnosticGroup(title: L10n.text("云体几何与可解释性", "Cloud Geometry & Explainability")) {
                    diagnosticRow(L10n.text("几何代理", "Geometry proxy"), report["cloud_geometry_proxy_source"])
                    diagnosticRow(L10n.text("几何支持样本", "Support count"), report["cloud_geometry_support_count"])
                    diagnosticRow(L10n.text("几何不确定度", "Geometry uncertainty"), report["cloud_geometry_uncertainty_m"], digits: 0, suffix: " m")
                    diagnosticRow(L10n.text("几何支持度", "Geometry confidence"), report["cloud_geometry_confidence"], percentValue: true)
                    diagnosticRow(L10n.text("置信度语义", "Confidence semantics"), report["confidence_kind"] ?? report["confidence_score_semantics"])
                    diagnosticRow(L10n.text("质量指数语义", "Quality index semantics"), report["quality_index_semantics"])
                    diagnosticRow(L10n.t("主压力族"), familyLabel(report["dominant_burnable_pressure_family"]))
                }
                WorkGenusPhaseDiagnosis(report: report)
                if let scores = report["scene_scores"] as? JSONObject, !scores.isEmpty {
                    WorkDiagnosticGroup(title: L10n.text("场景分数", "Regime Scores")) {
                        ForEach(scores.keys.sorted(), id: \.self) { key in
                            diagnosticRow(key, scores[key], percentValue: true)
                        }
                    }
                }
                if report["nowcast"] as? JSONObject == nil {
                    WorkSharedDiagnosis(report: report)
                }
                if let aerosol = report["aerosol"] as? JSONObject {
                    WorkDiagnosticGroup(title: L10n.text("气溶胶来源", "Aerosol Source")) {
                        diagnosticRow("AOD 550", aerosol["aod550"], digits: 3)
                        diagnosticRow(L10n.text("来源", "Source"), aerosol["source"])
                        diagnosticRow(L10n.text("数据质量", "Quality"), aerosol["quality"])
                    }
                }
                if let source = report["profile_source"] as? JSONObject {
                    WorkDiagnosticGroup(title: L10n.text("剖面能力", "Profile Capability")) {
                        let available = strictBool(source["available"]) == true
                        diagnosticRow(L10n.text("冻结剖面", "Frozen profile"),
                                      available ? L10n.text("可查询", "Available") : L10n.text("不可用", "Unavailable"))
                        if !available { diagnosticRow(L10n.text("原因", "Reason"), source["reason"]) }
                        if let expires = source["expires_at_utc"] as? String {
                            diagnosticRow(L10n.text("冻结源有效期", "Frozen source expires"), expires)
                        }
                    }
                }
                if let provenance = report["data_provenance"] as? JSONObject {
                    WorkDiagnosticGroup(title: L10n.text("数据来源", "Data Provenance")) {
                        ForEach(provenance.keys.sorted(), id: \.self) { key in
                            diagnosticRow(key, provenance[key])
                        }
                    }
                }
                if (report["model_source"] as? String) == "ec" || report["ecmwf_provenance"] != nil {
                    WorkDiagnosticGroup(title: L10n.text("EC 数据来源与限制", "EC sources & limitations")) {
                        ForEach(ECReportProvenance.rows(report, text: { L10n.text($0, $1) }), id: \.0) { row in
                            VStack(alignment: .leading, spacing: 3) {
                                Text(row.0).foregroundStyle(.secondary)
                                Text(row.1).textSelection(.enabled)
                                    .fixedSize(horizontal: false, vertical: true)
                            }.font(.system(size: 10)).frame(maxWidth: .infinity, alignment: .leading)
                        }
                    }
                }
                if let map = report["map_capability"] as? JSONObject,
                   strictBool(map["available"]) == false,
                   let reason = map["reason"] as? String {
                    Label(friendlyEngineMessage(reason), systemImage: "map")
                        .font(.system(size: 10)).foregroundStyle(.secondary)
                        .lineLimit(2).help(friendlyEngineMessage(reason))
                }
            } else {
                Text(L10n.t(waiting)).foregroundStyle(.secondary).frame(maxWidth: .infinity, minHeight: 160)
            }
        }.padding(18).frame(maxWidth: .infinity, alignment: .leading).workSurface()
    }
}

private struct WorkGenusPhaseDiagnosis: View {
    let report: JSONObject

    var body: some View {
        WorkDiagnosticGroup(title: L10n.text("云属与相态（模型代理 · 不参与评分）", "Cloud Genus & Phase (Model Proxy · Non-Scoring)")) {
            if let genus = report["cloud_genus_proxy"] as? JSONObject {
                let label = genus["label"] as? String ?? "unknown"
                if label != "unknown" {
                    HStack(alignment: .firstTextBaseline, spacing: 10) {
                        Text(L10n.text("云属代理", "Genus proxy")).foregroundStyle(.secondary)
                        Spacer(minLength: 10)
                        Text(genusLabel(label))
                            .multilineTextAlignment(.trailing)
                        Text(percent(genus["confidence"])).monospacedDigit().foregroundStyle(.secondary)
                    }.font(.system(size: 10))
                    if let candidates = topCandidates(genus["candidate_scores"], limit: 3) {
                        HStack(alignment: .firstTextBaseline, spacing: 10) {
                            Text(L10n.text("候选 Top3", "Top 3 candidates")).foregroundStyle(.secondary)
                            Spacer(minLength: 10)
                            Text(candidates).multilineTextAlignment(.trailing).lineLimit(2)
                        }.font(.system(size: 10))
                    }
                } else if let compatible = compatibleGenera(report) {
                    HStack(alignment: .firstTextBaseline, spacing: 10) {
                        Text(L10n.text("云属未定", "Genus unresolved")).foregroundStyle(.secondary)
                        Spacer(minLength: 10)
                        Text(L10n.text("压力族仅兼容 \(compatible)", "Compatible with \(compatible)"))
                            .multilineTextAlignment(.trailing).lineLimit(2)
                    }.font(.system(size: 10))
                }
                diagnosticRow(L10n.text("推断依据", "Inference basis"), genus["source"])
                diagnosticRow(L10n.text("评分影响", "Scoring effect"),
                              strictBool(genus["scoring_effect"]) == false ? L10n.text("不参与评分", "Non-scoring") : "—")
            } else {
                diagnosticRow(L10n.text("云属代理", "Genus proxy"), "—")
            }
            phaseRows(report["cloud_phase_proxy"])
        }
    }

    @ViewBuilder
    private func phaseRows(_ phase: Any?) -> some View {
        if let phase = phase as? JSONObject {
            let label = phase["label"] as? String ?? "unknown"
            if label == "unknown", phase["source"] as? String == "not-resolved-for-native-burnable-target" {
                diagnosticRow(L10n.text("相态", "Phase"),
                              L10n.text("未解析（GFS 桌面点预测不解析目标云相态）", "Unresolved (GFS point forecast does not resolve target cloud phase)"))
            } else {
                let iceVal = number(phase["ice_fraction"]).flatMap { (0.0...1.0).contains($0) ? $0 : nil }
                let iceText = iceVal.map {
                    L10n.text(" · 冰含量占比 \(Int(($0 * 100).rounded()))%",
                              " · Ice fraction \(Int(($0 * 100).rounded()))%")
                } ?? ""
                diagnosticRow(L10n.text("相态", "Phase"), "\(phaseLabel(label))\(iceText)")
                diagnosticRow(L10n.text("相态置信度", "Phase confidence"), phase["confidence"], percentValue: true)
            }
        } else if phase == nil {
            diagnosticRow(L10n.text("相态", "Phase"), "—")
        } else {
            diagnosticRow(L10n.text("相态", "Phase"), phase)
        }
    }

    private func topCandidates(_ scores: Any?, limit: Int) -> String? {
        guard let scores = scores as? JSONObject, !scores.isEmpty else { return nil }
        let validEntries: [(String, Double)] = scores.compactMap { key, value in
            guard let score = number(value), (0.0...1.0).contains(score) else { return nil }
            return (key, score)
        }
        let ranked = validEntries.sorted { $0.1 > $1.1 }
        let top = ranked.prefix(limit).map { key, score in
            "\(genusLabel(key)) \(Int((score * 100).rounded()))%"
        }
        return top.isEmpty ? nil : top.joined(separator: " · ")
    }

    private func compatibleGenera(_ report: JSONObject) -> String? {
        guard let diagnosis = report["dominant_burnable_cloud_genus_diagnosis"] as? JSONObject,
              let genera = diagnosis["compatible_genera"] as? [String], !genera.isEmpty else { return nil }
        return genera.map(genusLabel).joined(separator: " / ")
    }
}

/// B1 天空语义：观测窗口时段条（方案 UI_REFRESH B1）——渐变窗口区间 +
/// 最佳时刻点 + 观测点时区倒计时；无窗口数据时回退文字行。
private func lightWindowRange(_ report: JSONObject?, _ key: String) -> String? {
    guard let windows = report?["light_windows"] as? JSONObject,
          let window = windows[key] as? JSONObject,
          let startRaw = window["start_local"] as? String,
          let endRaw = window["end_local"] as? String else { return nil }
    let start = timeLabel(startRaw)
    let end = timeLabel(endRaw)
    guard start != "—", end != "—" else { return nil }
    return "\(start)–\(end)"
}

struct SkyTimeline: View {
    let report: JSONObject?
    let timezone: String
    @Environment(\.colorScheme) private var scheme

    private func minutes(_ hhmm: String) -> Int? {
        let parts = hhmm.split(separator: ":")
        guard parts.count == 2, let h = Int(parts[0]), let m = Int(parts[1]),
              (0...23).contains(h), (0...59).contains(m) else { return nil }
        return h * 60 + m
    }

    /// 观测点时区下 HH:mm 对应的时刻；优先锚定报告 target_date，早于窗口起点视为次日凌晨（跨午夜）。
    private func pointDate(_ minutesValue: Int, start: Int, targetDate: String?) -> Date {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = TimeZone(identifier: timezone) ?? .current
        var components: DateComponents
        if let targetDate {
            let parts = targetDate.split(separator: "-")
            if parts.count == 3, let y = Int(parts[0]), let mo = Int(parts[1]), let d = Int(parts[2]) {
                components = DateComponents(year: y, month: mo, day: d)
            } else {
                components = calendar.dateComponents([.year, .month, .day], from: Date())
            }
        } else {
            components = calendar.dateComponents([.year, .month, .day], from: Date())
        }
        components.hour = minutesValue / 60
        components.minute = minutesValue % 60
        let base = calendar.date(from: components) ?? Date()
        if minutesValue >= start { return base }
        return calendar.date(byAdding: .day, value: 1, to: base) ?? base
    }

    private func countdown(_ interval: TimeInterval) -> String {
        guard interval.isFinite, interval > 0 else {
            return L10n.text("0 分钟", "0 min")
        }
        let clampedMinutes = Int(Swift.min(interval / 60.0, Double(24 * 60 * 365)))
        let hours = clampedMinutes / 60
        let minutesValue = clampedMinutes % 60
        return hours > 0
            ? L10n.text("\(hours) 小时 \(minutesValue) 分", "\(hours)h \(minutesValue)m")
            : L10n.text("\(minutesValue) 分钟", "\(minutesValue) min")
    }

    @ViewBuilder
    private var lightWindowsRow: some View {
        let golden = lightWindowRange(report, "golden_hour")
        let blue = lightWindowRange(report, "blue_hour")
        if golden != nil || blue != nil {
            HStack(spacing: 6) {
                if let golden {
                    HStack(spacing: 3) {
                        Image(systemName: "sun.horizon.fill")
                            .foregroundStyle(Color(red: 0.85, green: 0.56, blue: 0.14))
                        Text("\(L10n.text("金色", "Golden")) \(golden)")
                            .monospacedDigit()
                    }
                    .font(.system(size: 9.5))
                    .foregroundStyle(.secondary)
                }
                if let blue {
                    HStack(spacing: 3) {
                        Image(systemName: "moon.stars.fill")
                            .foregroundStyle(Color(red: 0.25, green: 0.45, blue: 0.85))
                        Text("\(L10n.text("蓝调", "Blue")) \(blue)")
                            .monospacedDigit()
                    }
                    .font(.system(size: 9.5))
                    .foregroundStyle(.secondary)
                }
            }
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            if let window = report?["timing_window"] as? JSONObject,
               let startRaw = window["start_time_local"] as? String,
               let endRaw = window["end_time_local"] as? String,
               let start = minutes(timeLabel(startRaw)),
               let end = minutes(timeLabel(endRaw)) {
                let startLabel = timeLabel(startRaw)
                let endLabel = timeLabel(endRaw)
                let bestRaw = report?["best_time_local"] as? String
                let bestLabel = bestRaw.map { timeLabel($0) }.flatMap { $0 == "—" ? nil : $0 }
                let best = bestLabel.flatMap(minutes)
                let span = (end - start <= 0) ? end - start + 1440 : end - start
                let targetDate = report?["target_date"] as? String
                let now = Date()
                let startDate = pointDate(start, start: start, targetDate: targetDate)
                let endDate = pointDate(end % 1440, start: start, targetDate: targetDate)
                let inWindow = now >= startDate && now <= endDate
                let bestDate = best.map { pointDate($0, start: start, targetDate: targetDate) }
                GeometryReader { geo in
                    ZStack(alignment: .leading) {
                        Capsule().fill(.quaternary.opacity(0.5))
                        // 窗口区间：按窗口跨度在轴上定位（跨午夜已归一化）。
                        Capsule()
                            .fill(FSDesign.accentGradient(dark: scheme == .dark))
                            .frame(width: geo.size.width * CGFloat(span) / CGFloat(max(span, 1)))
                        if let best {
                            let rel = Double((best < start ? best + 1440 : best) - start) / Double(max(span, 1))
                            let clamped = min(max(rel, 0.0), 1.0)
                            Circle()
                                .fill(Color.white)
                                .frame(width: 8, height: 8)
                                .overlay { Circle().strokeBorder(FSDesign.chipForeground("done", dark: scheme == .dark), lineWidth: 1.5) }
                                .offset(x: geo.size.width * CGFloat(clamped) - 4.0)
                        }
                    }
                }
                .frame(height: 8)
                HStack {
                    Text(startLabel).monospacedDigit()
                    Spacer()
                    if let bestLabel, let bestDate {
                        Text(inWindow && bestDate > now
                             ? L10n.text("最佳时刻 \(bestLabel) · \(countdown(bestDate.timeIntervalSinceNow))后",
                                         "Best \(bestLabel) · in \(countdown(bestDate.timeIntervalSinceNow))")
                             : L10n.text("最佳时刻 \(bestLabel)", "Best \(bestLabel)"))
                            .foregroundStyle(FSDesign.chipForeground("done", dark: scheme == .dark))
                    }
                    Spacer()
                    Text(endLabel).monospacedDigit()
                }
                .font(.system(size: 9)).monospacedDigit().foregroundStyle(.secondary)
                .accessibilityElement(children: .ignore)
                .accessibilityLabel("观测窗口 \(startLabel) 至 \(endLabel)\(bestLabel.map { "，最佳时刻 \($0)" } ?? "")")
            } else {
                Text(L10n.tf("推荐窗口 %@", windowLabel(report)))
                    .fireSkyFont(size: 10, relativeTo: .caption).foregroundStyle(.secondary)
            }
            lightWindowsRow
        }
    }
}

private func metricValue(_ key: String, _ report: JSONObject?) -> String {
    guard let report else { return "—" }
    let components = report["quality_components"] as? JSONObject ?? [:]
    switch key {
    case "aod": return format(components["quality_aod550"] ?? report["quality_aod550"])
    case "cloud_layer": return cloudLayerMetricValue(report)
    case "duration": return format(report["duration_minutes"] ?? components["duration_minutes"], digits: 0)
    case "confidence": return percent(report["confidence_score"])
    case "convective": return format(report["convective_risk"])
    case "burnable": return percent(components["burnable_cloud_coverage_effective"] ?? report["burnable_cloud_coverage_effective"])
    // 0–1 比例字段统一百分比口径，与逐时台账 ratioText、Web MetricsGrid score() 一致。
    case "material": return ratioText(components["cloud_material"])
    case "brightness": return ratioText(components["brightness_color"])
    case "incoming": return format(components["incoming_aod_illumination_factor"])
    case "contrast": return format(components["observer_aod_contrast_factor"])
    default: return "—"
    }
}

private func cloudLayerMetricValue(_ report: JSONObject?) -> String {
    guard let report,
          let base = number(report["dominant_burnable_cloud_base_agl_mean_m"]),
          let top = number(report["dominant_burnable_cloud_top_agl_mean_m"]),
          top >= base else {
        return "—"
    }
    return String(format: "%.1f–%.1f km", base / 1000, top / 1000)
}

private func summaryText(_ report: JSONObject) -> String {
    if let text = report["summary"] as? String, !text.isEmpty { return text }
    if let values = report["summary"] as? [Any] {
        let lines = values.compactMap { value -> String? in
            guard let text = value as? String, !text.isEmpty else { return nil }
            return "• \(text)"
        }
        if !lines.isEmpty { return lines.joined(separator: "\n") }
    }
    return L10n.text("暂无文字摘要", "No text summary available")
}

private func phaseLabel(_ value: String) -> String {
    switch value {
    case "ice": return L10n.text("冰相成分", "Ice phase")
    case "water": return L10n.text("液态水成分", "Liquid water phase")
    case "mixed": return L10n.text("冰水混合成分", "Mixed ice/liquid phase")
    default: return L10n.text("相态未知", "Phase unknown")
    }
}

/// Cycle chip text, e.g. "2026-11-12 06:00Z"; model_cycles values are UTC ISO strings.
private func cycleLabel(_ model: String, _ report: JSONObject?) -> String? {
    let cycles = report?["model_cycles"] as? JSONObject
    let value = cycles?[model] as? String ?? report?["cycle_time_utc"] as? String
    guard let value, value.count >= 16 else { return nil }
    let text = value.prefix(16).replacingOccurrences(of: "T", with: " ")
    return value.contains("+00:00") || value.hasSuffix("Z") ? text + "Z" : text
}

/// One-line model source note, mirroring the Web source description.
private func modelSourceNote(_ model: String, report: JSONObject? = nil, usesGeosFP: Bool = false) -> String {
    let aerosolData = report?["aerosol"] as? JSONObject
    let aerosolSource = aerosolData?["source"] as? String
    let geosFP = aerosolSource.map { $0.lowercased().hasPrefix("geos-fp") } ?? usesGeosFP
    if model == "ec" {
        let rows = ECReportProvenance.rows(report ?? [:], text: { L10n.text($0, $1) })
        return "EC Open Data · \(rows[0].1) · \(rows[4].1)"
    }
    if geosFP {
        return L10n.text("GFS 0.25° 全量云场评分 · GEOS-FP 气溶胶",
                        "GFS 0.25° full cloud-field scoring · GEOS-FP aerosol")
    }
    return L10n.text("GFS 0.25° 全量云场评分 · CAMS 气溶胶",
                    "GFS 0.25° full cloud-field scoring · CAMS aerosol")
}
