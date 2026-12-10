import Foundation
import CoreFoundation

enum ReportDiagnosticValue {
    static func text(_ value: Any?, digits: Int = 2, suffix: String = "",
                     percent: Bool = false, label: (String) -> String = { $0 }) -> String {
        guard let value, !(value is NSNull) else { return "—" }
        if let number = value as? NSNumber {
            if CFGetTypeID(number) == CFBooleanGetTypeID() {
                return number.boolValue ? L10n.text("是", "Yes") : L10n.text("否", "No")
            }
            let raw = number.doubleValue
            guard raw.isFinite else { return "—" }
            if percent {
                let pct = raw * 100.0
                let cleanPct = abs(pct) < 0.5 ? 0.0 : pct
                return String(format: "%.0f%%", cleanPct)
            }
            let safeDigits = min(max(digits, 0), 12)
            let clean = abs(raw) < 0.5 * pow(10.0, -Double(safeDigits)) ? 0.0 : raw
            return String(format: "%.*f%@", safeDigits, clean, suffix)
        }
        if let string = value as? String {
            return suffix.isEmpty ? label(string) : "\(string)\(suffix)"
        }
        if let list = value as? [Any] {
            return list.map { text($0, label: label) }.joined(separator: L10n.text("、", ", "))
        }
        if let object = value as? [String: Any] {
            return object.keys.sorted().map { "\($0)=\(text(object[$0], label: label))" }.joined(separator: " · ")
        }
        return String(describing: value)
    }
}

struct AODSummary {
    let values: [Double]
    let sources: [String]
    let detail: String
    var available: Bool { !values.isEmpty }
    var source: String {
        // 硬规则 2：无任何环境读数时不得冒充来源；仅在确有读数时声明 CAMS/GEOS-FP/其他/混合。
        if sources.isEmpty { return L10n.text("暂无来源", "No source") }
        if sources.allSatisfy({ $0 == "CAMS" }) { return "CAMS" }
        if sources.allSatisfy({ $0 == "GEOS-FP" }) { return "GEOS-FP" }
        return sources.allSatisfy({ $0 != "CAMS" && $0 != "GEOS-FP" })
            ? L10n.text("其他来源", "Other source")
            : L10n.text("混合来源", "Mixed sources")
    }
    var value: String {
        guard let low = values.min(), let high = values.max() else { return "—" }
        let first = String(format: "%.2f", low), last = String(format: "%.2f", high)
        return first == last ? first : "\(first) – \(last)"
    }
    var caption: String {
        if values.isEmpty { return L10n.text("暂无可用 AOD 观测", "No AOD reading available") }
        return Set(values).count > 1
            ? L10n.text("事件时刻取值范围 · 未取平均", "Event-time range · unaveraged")
            : L10n.text("事件时刻 · 气溶胶光学厚度", "Event time · aerosol optical depth")
    }

    static func reading(reports: [[String: Any]]) -> AODSummary {
        var values: [Double] = []
        var sources: [String] = []
        var details: [String] = []
        for report in reports {
            guard let aerosol = report["aerosol"] as? [String: Any],
                  let number = aerosol["aod550"] as? NSNumber,
                  CFGetTypeID(number) != CFBooleanGetTypeID(),
                  number.doubleValue.isFinite, number.doubleValue >= 0 else { continue }
            // Environmental reading, not a model's peak-quality component.
            let rawSource = aerosol["source"] as? String ?? ""
            let lowerSource = rawSource.lowercased()
            let quality = (aerosol["quality"] as? String ?? "").lowercased()
            let label: String
            if lowerSource.hasPrefix("geos") || quality == "geos-fp" {
                label = "GEOS-FP"
            } else if lowerSource.hasPrefix("cams") || quality == "cams" {
                label = "CAMS"
            } else {
                label = "OTHER"
            }
            values.append(number.doubleValue)
            sources.append(label)
            let time = report["anchor_local"] as? String ?? L10n.text("时刻未提供", "Time unavailable")
            details.append("\(time) · \(String(format: "%.4f", number.doubleValue)) · \(rawSource)")
        }
        let fallbackDetail = L10n.text("等待气溶胶环境读取", "Waiting for aerosol reading")
        return AODSummary(values: values, sources: sources,
                          detail: details.isEmpty ? fallbackDetail : Array(Set(details)).sorted().joined(separator: "\n"))
    }
}

struct ForecastCurvePoint: Identifiable {
    let model: String
    let time: Date
    let quality: Double
    let segment: Int
    // Raw valid_time_local label, used to match the shared local selected time.
    let local: String
    var id: String { "\(model)-\(time.timeIntervalSince1970)-\(segment)" }
    var series: String { "\(model)-\(segment)" }
}

/// One 0–1 ratio series sample (可烧云占比 / 可烧比例 / 回程透过率), kept on its own
/// percent axis rather than the fixed 0–2.5 quality axis.
struct ForecastRatioPoint: Identifiable {
    let model: String
    let time: Date
    let local: String
    let value: Double
    let kind: String
    let segment: Int
    var id: String { "\(kind)-\(model)-\(time.timeIntervalSince1970)-\(segment)" }
    var series: String { "\(kind)-\(model)-\(segment)" }
}

struct ForecastComparison {
    static let models = ["gfs", "ec"]
    let result: [String: Any]?

    func error(_ model: String) -> String? {
        (result?["model_errors"] as? [String: Any])?[model] as? String
    }

    func report(_ model: String) -> [String: Any]? {
        guard error(model) == nil else { return nil }
        return (result?["model_results"] as? [String: Any])?[model] as? [String: Any]
    }

    func status(_ model: String) -> String {
        if error(model) != nil { return "未完成" }
        if report(model) != nil { return "预测完成" }
        return result == nil ? "等待预测" : "暂无结果"
    }

    func peak(_ model: String) -> Double? {
        let report = report(model)
        guard let number = (report?["peak_quality_index"] ?? report?["quality_index"]) as? NSNumber,
              CFGetTypeID(number) != CFBooleanGetTypeID(),
              number.doubleValue.isFinite else { return nil }
        return number.doubleValue
    }

    var aod: AODSummary {
        AODSummary.reading(reports: Self.models.compactMap { report($0) })
    }

    func curve(timezone: String) -> [ForecastCurvePoint] {
        Self.models.flatMap { Self.curve(report: report($0), model: $0, timezone: timezone) }
            .sorted { $0.time < $1.time }
    }

    func ratioCurve(timezone: String) -> [ForecastRatioPoint] {
        Self.models.flatMap { Self.ratioCurve(report: report($0), model: $0, timezone: timezone) }
            .sorted { $0.time < $1.time }
    }

    /// AOD550 series from steps[].quality_aod550; missing values break the line.
    func aodCurve(timezone: String) -> [ForecastCurvePoint] {
        Self.models.flatMap { Self.aodCurve(report: report($0), model: $0, timezone: timezone) }
            .sorted { $0.time < $1.time }
    }

    static func isStepValid(_ step: [String: Any]) -> Bool {
        if let rawValid = step["valid"] {
            guard let number = rawValid as? NSNumber,
                  CFGetTypeID(number) == CFBooleanGetTypeID() else {
                return false
            }
            if !number.boolValue { return false }
        }
        if (step["selected_regime"] as? String) == "invalid" { return false }
        return true
    }

    private static let formatterLock = NSLock()
    private static let sharedISO: ISO8601DateFormatter = {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime]
        return f
    }()
    private static let sharedISOFractional: ISO8601DateFormatter = {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return f
    }()
    private static var localFormatters: [String: DateFormatter] = [:]

    static func parseISO8601(_ raw: String) -> Date? {
        formatterLock.lock()
        defer { formatterLock.unlock() }
        return sharedISO.date(from: raw) ?? sharedISOFractional.date(from: raw)
    }

    private static func parseStepDate(_ step: [String: Any], timezone: String) -> Date? {
        let utc = step["valid_time_utc"] as? String
        let label = utc ?? step["valid_time_local"] as? String ?? ""
        guard !label.isEmpty else { return nil }
        formatterLock.lock()
        defer { formatterLock.unlock() }
        if let date = sharedISO.date(from: label) ?? sharedISOFractional.date(from: label) {
            return date
        }
        guard utc == nil else { return nil }
        let local: DateFormatter
        if let cached = localFormatters[timezone] {
            local = cached
        } else {
            let created = stepLocalFormatter(timezone)
            if localFormatters.count > 16 { localFormatters.removeAll() }
            localFormatters[timezone] = created
            local = created
        }
        return local.date(from: label)
    }

    static func curve(report: [String: Any]?, model: String, timezone: String) -> [ForecastCurvePoint] {
        var points: [ForecastCurvePoint] = []
        var segment = 0
        var seen: Set<Date> = []
        for step in report?["steps"] as? [[String: Any]] ?? [] {
            let time = Self.parseStepDate(step, timezone: timezone)
            guard let time, Self.isStepValid(step),
                  let quality = step["instant_quality_index"] as? NSNumber,
                  CFGetTypeID(quality) != CFBooleanGetTypeID(),
                  quality.doubleValue.isFinite else {
                // Keep invalid samples as breaks rather than joining across them.
                segment += 1
                continue
            }
            guard seen.insert(time).inserted else { continue }
            points.append(ForecastCurvePoint(model: model, time: time, quality: quality.doubleValue,
                                             segment: segment, local: step["valid_time_local"] as? String ?? ""))
        }
        return points.sorted { $0.time < $1.time }
    }

    /// Three 0–1 series: burnable_cloud_coverage, forward_burnable_cloud_ratio,
    /// observer_return_transmission. Missing values break the line instead of plotting 0.
    static func ratioCurve(report: [String: Any]?, model: String, timezone: String) -> [ForecastRatioPoint] {
        let kinds: [(String, String)] = [
            ("coverage", "burnable_cloud_coverage"),
            ("ratio", "forward_burnable_cloud_ratio"),
            ("transmission", "observer_return_transmission"),
        ]
        let steps = report?["steps"] as? [[String: Any]] ?? []
        let parsedDates = steps.map { Self.parseStepDate($0, timezone: timezone) }
        var points: [ForecastRatioPoint] = []
        for (kind, key) in kinds {
            var segment = 0
            var seen: Set<Date> = []
            for (step, time) in zip(steps, parsedDates) {
                guard let time, Self.isStepValid(step),
                      let value = step[key] as? NSNumber,
                      CFGetTypeID(value) != CFBooleanGetTypeID(),
                      value.doubleValue.isFinite else {
                    segment += 1
                    continue
                }
                guard seen.insert(time).inserted else { continue }
                points.append(ForecastRatioPoint(model: model, time: time,
                                                 local: step["valid_time_local"] as? String ?? "",
                                                 value: min(max(value.doubleValue, 0), 1),
                                                 kind: kind, segment: segment))
            }
        }
        return points
    }

    static func aodCurve(report: [String: Any]?, model: String, timezone: String) -> [ForecastCurvePoint] {
        var points: [ForecastCurvePoint] = []
        var segment = 0
        var seen: Set<Date> = []
        for step in report?["steps"] as? [[String: Any]] ?? [] {
            let time = Self.parseStepDate(step, timezone: timezone)
            guard let time, Self.isStepValid(step),
                  let aod = step["quality_aod550"] as? NSNumber,
                  CFGetTypeID(aod) != CFBooleanGetTypeID(),
                  aod.doubleValue.isFinite, aod.doubleValue >= 0 else {
                segment += 1
                continue
            }
            guard seen.insert(time).inserted else { continue }
            points.append(ForecastCurvePoint(model: model, time: time, quality: aod.doubleValue,
                                             segment: segment, local: step["valid_time_local"] as? String ?? ""))
        }
        return points
    }

    static func stepDate(_ step: [String: Any], iso: ISO8601DateFormatter,
                         fractional: ISO8601DateFormatter, local: DateFormatter) -> Date? {
        let utc = step["valid_time_utc"] as? String
        let label = utc ?? step["valid_time_local"] as? String ?? ""
        return iso.date(from: label) ?? fractional.date(from: label)
            ?? (utc == nil ? local.date(from: label) : nil)
    }

    static func stepLocalFormatter(_ timezone: String) -> DateFormatter {
        let local = DateFormatter()
        local.calendar = Calendar(identifier: .gregorian)
        local.locale = Locale(identifier: "en_US_POSIX")
        local.timeZone = TimeZone(identifier: timezone) ?? .current
        local.dateFormat = "yyyy-MM-dd'T'HH:mm:ss"
        return local
    }
}
