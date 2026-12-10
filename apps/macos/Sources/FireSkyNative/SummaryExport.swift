import AppKit
import CoreFoundation
import Foundation
import SwiftUI
import UniformTypeIdentifiers

private func finiteExportDouble(_ value: Any?) -> Double? {
    guard let number = value as? NSNumber,
          CFGetTypeID(number) != CFBooleanGetTypeID(),
          number.doubleValue.isFinite else { return nil }
    return number.doubleValue
}

private func verifyExportDestination(_ url: URL) throws {
    let fm = FileManager.default
    if let attrs = try? fm.attributesOfItem(atPath: url.path) {
        let fileType = attrs[.type] as? FileAttributeType
        guard fileType == .typeRegular else {
            throw NSError(
                domain: "FireSkyExport",
                code: 1,
                userInfo: [
                    NSLocalizedDescriptionKey: L10n.text(
                        "目标路径不是普通文件（拒绝覆盖符号链接或目录）。",
                        "Destination is not a regular file (refusing to overwrite symlinks or directories)."
                    ),
                ]
            )
        }
    }
    if let parentAttrs = try? fm.attributesOfItem(atPath: url.deletingLastPathComponent().path),
       (parentAttrs[.type] as? FileAttributeType) == .typeSymbolicLink {
        throw NSError(
            domain: "FireSkyExport",
            code: 2,
            userInfo: [
                NSLocalizedDescriptionKey: L10n.text(
                    "目标父目录不能为符号链接。",
                    "Destination parent directory must not be a symbolic link."
                ),
            ]
        )
    }
}

/// 原生文本导出：使用 NSSavePanel / NSPasteboard，不引入外部服务。
/// 导出内容全部来自已发布的 Rust 报告与 Store 参数，不在 SwiftUI 重算科学结论。
enum SummaryExport {
    @MainActor
    static func save(_ text: String, suggestedFilename: String) {
        let panel = NSSavePanel()
        panel.nameFieldStringValue = suggestedFilename
        panel.allowedContentTypes = [.plainText]
        panel.canCreateDirectories = true
        panel.message = L10n.text("选择保存 FireSky 观测摘要的位置", "Choose where to save the FireSky observation summary")
        panel.begin { response in
            guard response == .OK, let url = panel.url else { return }
            do {
                try verifyExportDestination(url)
                try text.write(to: url, atomically: true, encoding: .utf8)
            } catch {
                NSAlert(error: error).runModal()
            }
        }
    }

    @MainActor
    static func copy(_ text: String) {
        let pasteboard = NSPasteboard.general
        pasteboard.clearContents()
        pasteboard.setString(text, forType: .string)
    }

    @MainActor
    private static func sanitizedBaseName(_ store: Store) -> String {
        let invalid = CharacterSet(charactersIn: "/\\:*?\"<>|")
            .union(.whitespacesAndNewlines)
            .union(.controlCharacters)
        var raw = store.resultTitle
            .components(separatedBy: invalid)
            .filter { !$0.isEmpty }
            .joined(separator: "_")
        while raw.hasPrefix(".") {
            raw.removeFirst()
        }
        if raw.count > 80 {
            raw = String(raw.prefix(80))
        }
        return raw.isEmpty ? "Forecast" : raw
    }

    @MainActor
    static func suggestedFilename(_ store: Store) -> String {
        let base = sanitizedBaseName(store)
        return L10n.text("FireSky_\(base)_摘要.txt", "FireSky_\(base)_summary.txt")
    }

    @MainActor
    static func summaryText(store: Store, comparison: ForecastComparison) -> String {
        var lines: [String] = []
        let colon = L10n.text("：", ": ")
        let semi = L10n.text("；", "; ")
        lines.append(L10n.text("FireSky 观测摘要", "FireSky observation summary"))
        lines.append(String(format: L10n.text("导出时间：%@", "Exported: %@"),
                            ISO8601DateFormatter().string(from: Date())))
        let exportParams = store.resultKind == .point ? store.resultParams : nil
        let exportName = (exportParams?["name"] as? String).flatMap { $0.isEmpty ? nil : $0 } ?? store.name
        let exportLat = finiteExportDouble(exportParams?["lat"]) ?? store.lat
        let exportLon = finiteExportDouble(exportParams?["lon"]) ?? store.lon
        let exportTimezone = (exportParams?["timezone_name"] as? String).flatMap { $0.isEmpty ? nil : $0 } ?? store.timezone
        let coordSummary = formatLatLon(exportLat, exportLon, digits: 4)
        lines.append(String(format: L10n.text("地点：%@ · %@", "Location: %@ · %@"),
                            exportName, coordSummary))
        lines.append(String(format: L10n.text("目标日期与现象：%@ · %@", "Target date and phenomenon: %@ · %@"),
                            store.resultTitle, L10n.t(store.resultPhenomenonLabel)))
        lines.append(String(format: L10n.text("时区：%@", "Time zone: %@"), exportTimezone))
        lines.append("")
        lines.append(L10n.text("结论", "Conclusion"))
        lines.append(conclusion(comparison))
        if let first = ForecastComparison.models.compactMap({ comparison.report($0) }).first {
            let best = timeText(first["best_time_local"] as? String)
            let window = windowText(first)
            if best != "—" || window != "—" {
                lines.append("\(L10n.text("最佳", "Best")) \(best) · \(L10n.text("窗口", "Window")) \(window)")
            }
            if let lightLine = lightWindowsText(first) {
                lines.append(lightLine)
            }
        }
        lines.append("")
        lines.append(L10n.text("模型状态", "Model status"))
        for model in ForecastComparison.models {
            if let report = comparison.report(model) {
                let rawLevel = report["peak_quality_level"] as? String
                    ?? report["quality_level"] as? String
                let level = rawLevel.map(L10n.qualityLevel)
                    ?? comparison.peak(model).map { String(format: "%.2f", $0) }
                    ?? "—"
                let quality = comparison.peak(model).map { String(format: "%.2f", $0) } ?? "—"
                let best = timeText(report["best_time_local"] as? String)
                let window = windowText(report)
                let status = L10n.status(comparison.status(model))
                let indexLabel = L10n.text("指数", "Index")
                let bestLabel = L10n.text("最佳", "Best")
                let windowLabel = L10n.text("窗口", "Window")
                let line = "\(model.uppercased())\(colon)\(status) · \(level) · \(indexLabel) \(quality)/2.5 · \(bestLabel) \(best) · \(windowLabel) \(window)"
                lines.append(line)
                if let limit = (report["quality_components"] as? [String: Any])?["quality_limiting_factor"] as? String,
                   !limit.isEmpty {
                    lines.append("  - \(L10n.text("主要限制", "Main limit"))\(colon)\(L10n.qualityLimit(limit))")
                }
            } else {
                lines.append("\(model.uppercased())\(colon)\(L10n.status(comparison.status(model))) · "
                             + (comparison.error(model) ?? L10n.text("无可用报告", "No available report")))
            }
        }
        lines.append("")
        lines.append(L10n.text("来源时效", "Source timeliness"))
        let timeliness = ForecastComparison.models.compactMap { model -> String? in
            guard let report = comparison.report(model) else { return nil }
            var parts: [String] = []
            if let cycle = report["cycle_time_utc"] as? String {
                parts.append("\(L10n.text("预测周期", "Cycle")) \(cycle)")
            }
            if let cache = report["cache"] as? [String: Any] {
                let status = cache["status"] as? String ?? "—"
                let generated = cache["generated_at_utc"] as? String
                parts.append("\(L10n.text("缓存", "Cache")) \(status)" + (generated.map { " · \($0)" } ?? ""))
            }
            if let provenance = report["data_provenance"] as? [String: Any], !provenance.isEmpty {
                let detail = provenance.keys.sorted().map { "\($0)=\(String(describing: provenance[$0] ?? ""))" }
                    .joined(separator: ", ")
                parts.append("\(L10n.text("数据来源", "Provenance")) \(detail)")
            }
            if let source = report["profile_source"] as? [String: Any],
               strictBool(source["available"]) == false {
                let reason = source["reason"] as? String ?? "—"
                parts.append("\(L10n.text("冻结剖面不可用", "Frozen profile unavailable"))\(colon)\(reason)")
            }
            return parts.isEmpty ? nil : "\(model.uppercased())\(colon)\(parts.joined(separator: semi))"
        }
        lines.append(contentsOf: timeliness.isEmpty
                     ? [L10n.text("未提供来源时效字段。", "No source-timeliness fields provided.")]
                     : timeliness)
        lines.append("")
        lines.append(L10n.text("缺测与限制", "Missing data and limits"))
        var missing: [String] = []
        for model in ForecastComparison.models {
            if let error = comparison.error(model) { missing.append("\(model.uppercased())\(colon)\(error)") }
        }
        if store.resultParametersStale {
            missing.append(L10n.text("当前结果对应旧参数，可点「按新参数重算」更新。",
                                     "This result uses earlier parameters; recompute with current parameters to update."))
        }
        if missing.isEmpty {
            lines.append(L10n.text("报告未提供额外缺测说明；缺测不按 0 处理，失败模式不平均或补齐。",
                                   "No additional missing-data note was provided. Missing values are not treated as zero and failed models are not averaged or filled."))
        } else {
            lines.append(contentsOf: missing.map { "- \($0)" })
        }
        return lines.joined(separator: "\n")
    }

    @MainActor
    private static func conclusion(_ comparison: ForecastComparison) -> String {
        let available = ForecastComparison.models.compactMap { model -> (String, String)? in
            guard let report = comparison.report(model) else { return nil }
            let rawLevel = report["peak_quality_level"] as? String ?? report["quality_level"] as? String
            let level = rawLevel.map(L10n.qualityLevel) ?? "—"
            return (model.uppercased(), level)
        }
        if available.isEmpty { return L10n.text("尚无可用模型结果。", "No model result is available yet.") }
        if available.count == 1 {
            return String(format: L10n.text("仅 %1$@ 可用：%2$@", "Only %1$@ is available: %2$@"),
                          available[0].0, available[0].1)
        }
        if Set(available.map { $0.1 }).count == 1 {
            return String(format: L10n.text("两个模式结论一致：%@", "Both models agree: %@"), available[0].1)
        }
        return available.map { "\($0.0) \($0.1)" }.joined(separator: " · ")
    }

    private static func timeText(_ value: String?) -> String {
        guard let raw = value?.trimmingCharacters(in: .whitespacesAndNewlines),
              extractClockHHMM(raw) != nil else { return "—" }
        let replaced = raw.replacingOccurrences(of: "T", with: " ")
        return String(replaced.prefix(16))
    }

    private static func windowText(_ report: [String: Any]) -> String {
        guard let timing = report["timing_window"] as? [String: Any],
              let start = timing["start_time_local"] as? String,
              let end = timing["end_time_local"] as? String else { return "—" }
        let startLabel = timeText(start)
        let endLabel = timeText(end)
        guard startLabel != "—" || endLabel != "—" else { return "—" }
        return "\(startLabel) – \(endLabel)"
    }

    private static func lightWindowsText(_ report: [String: Any]) -> String? {
        guard let windows = report["light_windows"] as? [String: Any] else { return nil }
        func range(_ key: String) -> String? {
            guard let obj = windows[key] as? [String: Any],
                  let start = extractClockHHMM(obj["start_local"] as? String),
                  let end = extractClockHHMM(obj["end_local"] as? String) else { return nil }
            return "\(start)–\(end)"
        }
        var parts: [String] = []
        if let golden = range("golden_hour") {
            parts.append("\(L10n.text("金色时刻", "Golden Hour")) \(golden)")
        }
        if let blue = range("blue_hour") {
            parts.append("\(L10n.text("蓝调时刻", "Blue Hour")) \(blue)")
        }
        return parts.isEmpty ? nil : parts.joined(separator: " · ")
    }

    @MainActor
    static func posterImage(store: Store, comparison: ForecastComparison) -> NSImage? {
        let view = GlowPosterCardView(store: store, comparison: comparison)
        let renderer = ImageRenderer(content: view)
        renderer.scale = 2.0
        return renderer.nsImage
    }

    @MainActor
    static func copyPoster(store: Store, comparison: ForecastComparison) {
        guard let image = posterImage(store: store, comparison: comparison) else { return }
        let pasteboard = NSPasteboard.general
        pasteboard.clearContents()
        pasteboard.writeObjects([image])
    }

    @MainActor
    static func savePoster(store: Store, comparison: ForecastComparison) {
        guard let image = posterImage(store: store, comparison: comparison),
              let tiff = image.tiffRepresentation,
              let bitmap = NSBitmapImageRep(data: tiff),
              let png = bitmap.representation(using: .png, properties: [:]) else { return }
        let panel = NSSavePanel()
        let base = sanitizedBaseName(store)
        panel.nameFieldStringValue = L10n.text("FireSky_\(base)_追霞卡.png", "FireSky_\(base)_glow_card.png")
        panel.allowedContentTypes = [.png]
        panel.canCreateDirectories = true
        panel.message = L10n.text("选择保存追霞海报卡片 PNG 的位置", "Choose where to save the FireSky glow poster PNG")
        panel.begin { response in
            guard response == .OK, let url = panel.url else { return }
            do {
                try verifyExportDestination(url)
                try png.write(to: url, options: .atomic)
            } catch {
                NSAlert(error: error).runModal()
            }
        }
    }
}

private struct GlowPosterCardView: View {
    let store: Store
    let comparison: ForecastComparison

    private var primaryModel: String? {
        for candidate in [store.selectedModel, "ec", "gfs"] where comparison.report(candidate) != nil {
            return candidate
        }
        return nil
    }

    private var primaryReport: JSONObject? {
        primaryModel.flatMap { comparison.report($0) }
    }

    private var peakScore: Double? {
        primaryModel.flatMap { comparison.peak($0) }
    }

    private var spectral: JSONObject? {
        primaryReport?["spectral_color"] as? JSONObject
    }

    private var radar: JSONObject? {
        primaryReport?["azimuth_radar"] as? JSONObject
    }

    private var skyColors: [Color] {
        if let hexes = spectral?["sky_gradient_hex"] as? [String] {
            let parsed = hexes.compactMap { Color(hexString: $0) }
            if !parsed.isEmpty { return parsed }
        }
        return [Color(.sRGB, red: 0.08, green: 0.14, blue: 0.30, opacity: 1),
                Color(.sRGB, red: 0.88, green: 0.42, blue: 0.22, opacity: 1)]
    }

    /// 硬规则 2：缺测或无效时步保持 nil，不伪造为 0 分柱。
    private var stepScores: [Double?] {
        let steps = primaryReport?["steps"] as? [JSONObject] ?? []
        return steps.map { step in
            guard ForecastComparison.isStepValid(step),
                  let raw = finiteExportDouble(step["instant_quality_index"]) else { return nil }
            return max(0.0, raw)
        }
    }

    var body: some View {
        let exportParams = store.resultKind == .point ? store.resultParams : nil
        let exportName = (exportParams?["name"] as? String).flatMap { $0.isEmpty ? nil : $0 } ?? store.name
        let exportDate = (exportParams?["target_date"] as? String).flatMap { $0.isEmpty ? nil : $0 } ?? store.targetDateLabel
        let exportLat = finiteExportDouble(exportParams?["lat"]) ?? store.lat
        let exportLon = finiteExportDouble(exportParams?["lon"]) ?? store.lon
        let grade = primaryReport?["peak_quality_level"] as? String
            ?? primaryReport?["quality_level"] as? String
            ?? L10n.text("火烧云预报", "Glow Forecast")
        let bestTime: String = {
            guard let raw = primaryReport?["best_time_local"] as? String,
                  extractClockHHMM(raw) != nil else { return "—" }
            return String(raw.replacingOccurrences(of: "T", with: " ").prefix(16))
        }()
        let colorHex = spectral?["peak_hex"] as? String ?? "#E8703A"
        let zhColor = spectral?["peak_label_zh"] as? String ?? ""
        let enColor = spectral?["peak_label_en"] as? String ?? ""
        let colorLabel = L10n.text(
            zhColor.isEmpty ? enColor : zhColor,
            enColor.isEmpty ? zhColor : enColor
        )
        let rawNote = (exportParams?["note"] as? String)
            ?? (store.resultParametersStale ? nil : store.spotNote)
            ?? ""
        let note = rawNote.trimmingCharacters(in: .whitespacesAndNewlines)
        let cardTitle = L10n.text("追霞预报卡", "GLOW CARD")
        let headerTitle = primaryModel.map { "FIRESKY · \(cardTitle) · \($0.uppercased())" } ?? "FIRESKY · \(cardTitle)"

        VStack(alignment: .leading, spacing: 14) {
            HStack {
                Text(headerTitle)
                    .font(.system(size: 11, weight: .bold))
                    .tracking(1.2)
                    .foregroundStyle(.white.opacity(0.85))
                Spacer()
                Text(L10n.t(store.resultPhenomenonLabel))
                    .font(.system(size: 11, weight: .semibold))
                    .padding(.horizontal, 10).padding(.vertical, 4)
                    .background(.white.opacity(0.18), in: Capsule())
                    .foregroundStyle(.white)
            }

            VStack(alignment: .leading, spacing: 4) {
                Text(exportName)
                    .font(.system(size: 24, weight: .bold))
                    .foregroundStyle(.white)
                Text(String(format: "%@ · %@%@", exportDate, formatLatLon(exportLat, exportLon, digits: 3),
                            note.isEmpty ? "" : " · \(note)"))
                    .font(.system(size: 12))
                    .foregroundStyle(.white.opacity(0.82))
            }

            HStack(alignment: .lastTextBaseline, spacing: 14) {
                Text(peakScore.map { String(format: "%.2f", $0) } ?? "—")
                    .font(.system(size: 46, weight: .heavy).monospacedDigit())
                    .foregroundStyle(.white)
                VStack(alignment: .leading, spacing: 3) {
                    Text("/ 2.5 · \(L10n.qualityLevel(grade))")
                        .font(.system(size: 14, weight: .semibold))
                        .foregroundStyle(.white)
                    Text(L10n.text("最佳时刻 \(bestTime)", "Best time \(bestTime)"))
                        .font(.system(size: 12).monospacedDigit())
                        .foregroundStyle(.white.opacity(0.85))
                }
                Spacer()
            }

            posterBarsSection

            HStack(spacing: 12) {
                if let swatch = Color(hexString: colorHex) {
                    HStack(spacing: 6) {
                        Circle().fill(swatch).frame(width: 12, height: 12)
                            .overlay(Circle().stroke(.white.opacity(0.8), lineWidth: 1))
                        Text(colorLabel.isEmpty ? colorHex : "\(colorLabel) \(colorHex)")
                            .font(.system(size: 11, weight: .medium))
                            .foregroundStyle(.white)
                    }
                }
                Spacer()
                let zhDir = radar?["best_direction_zh"] as? String ?? ""
                let enDir = radar?["best_direction_en"] as? String ?? ""
                let dir = L10n.text(
                    zhDir.isEmpty ? enDir : zhDir,
                    enDir.isEmpty ? zhDir : enDir
                )
                if !dir.isEmpty,
                   let deg = finiteExportDouble(radar?["best_azimuth_deg"]) {
                    Text(String(format: L10n.text("推荐朝向 %@（%.0f°）", "Best bearing %@ (%.0f°)"), dir, deg))
                        .font(.system(size: 11, weight: .semibold))
                        .foregroundStyle(.white.opacity(0.92))
                }
            }
        }
        .padding(20)
        .frame(width: 440)
        .background(
            LinearGradient(colors: skyColors, startPoint: .top, endPoint: .bottom)
                .overlay(Color.black.opacity(0.18))
        )
        .clipShape(RoundedRectangle(cornerRadius: 16))
    }

    @ViewBuilder
    private var posterBarsSection: some View {
        if stepScores.contains(where: { $0 != nil }) {
            HStack(alignment: .bottom, spacing: 3) {
                ForEach(Array(stepScores.enumerated()), id: \.offset) { _, val in
                    posterBar(val)
                }
            }
            .frame(height: 36, alignment: .bottom)
            .padding(8)
            .background(.black.opacity(0.18), in: RoundedRectangle(cornerRadius: 8))
        }
    }

    @ViewBuilder
    private func posterBar(_ val: Double?) -> some View {
        if let val, val.isFinite {
            let safe = max(0.0, val)
            let opacity: Double = min(1.0, max(0.28, safe / 2.2))
            let ratio: Double = min(safe, 2.5) / 2.5
            let barHeight: CGFloat = max(4.0, CGFloat(ratio) * 34.0)
            RoundedRectangle(cornerRadius: 2)
                .fill(Color.white.opacity(opacity))
                .frame(maxWidth: .infinity, minHeight: barHeight, maxHeight: barHeight)
        } else {
            RoundedRectangle(cornerRadius: 1)
                .fill(Color.white.opacity(0.08))
                .frame(maxWidth: .infinity, minHeight: 2, maxHeight: 2)
        }
    }
}

private extension Color {
    init?(hexString: String) {
        let trimmed = hexString.trimmingCharacters(in: .whitespacesAndNewlines)
        let hex = trimmed.hasPrefix("#") ? String(trimmed.dropFirst()) : trimmed
        guard hex.utf8.count == 6,
              hex.utf8.allSatisfy({
                  ($0 >= 0x30 && $0 <= 0x39)
                      || ($0 >= 0x41 && $0 <= 0x46)
                      || ($0 >= 0x61 && $0 <= 0x66)
              }),
              let val = UInt64(hex, radix: 16) else { return nil }
        let r = Double((val >> 16) & 0xFF) / 255.0
        let g = Double((val >> 8) & 0xFF) / 255.0
        let b = Double(val & 0xFF) / 255.0
        self.init(.sRGB, red: r, green: g, blue: b, opacity: 1.0)
    }
}
