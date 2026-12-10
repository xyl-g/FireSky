import CoreFoundation
import Foundation

struct PreparationActions {
    enum Primary { case download, forecast }
    let ready: Bool
    let busy: Bool
    let hasSession: Bool
    var historicalCacheMissing: Bool = false

    var primary: Primary { ready ? .forecast : .download }
    var canDownload: Bool { hasSession && !busy && !historicalCacheMissing }
    var downloadTitle: String {
        historicalCacheMissing
            ? L10n.text("历史缓存不完整", "Historical cache incomplete")
            : L10n.text("下载缺失数据", "Download Missing Data")
    }
    var canForecast: Bool { hasSession && ready && !busy }
}

struct DataRow: Identifiable {
    let source: String
    let ready: Bool
    let old: Bool
    let verified: Bool
    let latest: Bool
    let missing: Int
    /// 日期策略（v1.8.0）：past-local-cache-only 表示旧日期仅本地缓存。
    var policy: String = ""
    var historicalLocalOnly: Bool = false
    var aerosolSource: String = ""
    var localCycle: String = ""
    var latestCycle: String = ""

    private static func strictBoolValue(_ value: Any?) -> Bool? {
        guard let number = value as? NSNumber,
              CFGetTypeID(number) == CFBooleanGetTypeID() else { return nil }
        return number.boolValue
    }

    static func fromReport(_ dataset: [String: Any]) -> Self {
        let verified = strictBoolValue(dataset["verified"]) ?? false
        let latest = strictBoolValue(dataset["is_latest"]) ?? false
        let requested = (dataset["request_cycle"] as? String ?? "")
            .trimmingCharacters(in: .whitespacesAndNewlines)
        let missingCount: Int = {
            guard let num = dataset["missing_count"] as? NSNumber,
                  CFGetTypeID(num) != CFBooleanGetTypeID() else { return 0 }
            let val = num.doubleValue
            guard val.isFinite, val >= 0, val <= Double(Int.max / 2) else { return 0 }
            let rounded = val.rounded()
            guard abs(val - rounded) < 1e-6 else { return 0 }
            return Int(rounded)
        }()
        let policy = dataset["policy"] as? String ?? ""
        return Self(
            source: dataset["source"] as? String ?? "",
            ready: strictBoolValue(dataset["ready"]) ?? false,
            old: verified && !latest,
            verified: verified,
            latest: latest,
            missing: missingCount,
            policy: policy,
            historicalLocalOnly: strictBoolValue(dataset["historical_local_only"]) == true
                || policy == "past-local-cache-only"
                || policy == "past_local_only",
            aerosolSource: dataset["aerosol_source"] as? String ?? "",
            localCycle: requested.isEmpty ? dataset["latest_local_cycle"] as? String ?? "" : requested,
            latestCycle: dataset["latest_available_cycle_utc"] as? String ?? ""
        )
    }
    var id: String { source }
    var title: String {
        if source == "cams" && aerosolSource == "geos-fp" { return "GEOS-FP" }
        return source == "ecmwf"
            ? "EC"
            : source == "hsd"
                ? L10n.text("卫星帧", "Satellite Frames")
                : source.uppercased()
    }
    var needsCycleAgeConfirmation: Bool {
        ready && !historicalLocalOnly && (!verified || !latest)
    }
    var updateAvailable: Bool {
        ready && !historicalLocalOnly && verified && !latest
    }
    var status: String {
        if !ready {
            return historicalLocalOnly
                ? L10n.text("历史缓存缺失", "Historical cache missing")
                : L10n.text("需下载", "Download needed")
        }
        if historicalLocalOnly { return L10n.text("历史缓存", "Historical cache") }
        return updateAvailable
            ? L10n.text("可更新", "Update available")
            : verified
                ? L10n.text("已下载", "Downloaded")
                : L10n.text("待核验", "Unverified")
    }
    var detail: String {
        let base: String
        if historicalLocalOnly {
            if !ready {
                base = L10n.text("本地历史缓存不完整，无法联网补齐",
                                 "Local historical cache is incomplete and cannot be fetched online")
            } else if !verified {
                base = L10n.text("已找到历史缓存，发布周期未核验",
                                 "Historical cache found; publication cycle unverified")
            } else if !latest {
                base = L10n.text("已找到历史缓存，但存在较新发布周期",
                                 "Historical cache found; newer publication cycle exists")
            } else {
                base = L10n.text("已找到历史缓存，发布周期已核验",
                                 "Historical cache found; publication cycle verified")
            }
        } else {
            base = !ready
                ? (missing > 0
                    ? L10n.text("本次预测数据不完整", "Forecast inputs are incomplete")
                    : L10n.text("尚未下载本次预测数据", "Forecast inputs not downloaded yet"))
                : updateAvailable
                    ? L10n.text("有新发布的数据可更新", "A newer published cycle is available")
                    : verified
                        ? L10n.text("发布周期已核验", "Publication cycle verified")
                        : L10n.text("更新待核验", "Publication check pending")
        }
        let withPolicy = historicalLocalOnly
            ? L10n.text("旧日期仅本地缓存 · \(base)", "Historical local-cache only · \(base)")
            : base
        let cycleHint = Self.cycleHint(local: localCycle, latest: latestCycle)
        return cycleHint.isEmpty ? withPolicy : "\(withPolicy) · \(cycleHint)"
    }

    private static func isISOCyclePrefix(_ bytes: [UInt8]) -> Bool {
        guard bytes.count >= 13 else { return false }
        let digitIndices = [0, 1, 2, 3, 5, 6, 8, 9, 11, 12]
        guard bytes[4] == 0x2D, bytes[7] == 0x2D,
              bytes[10] == 0x54 || bytes[10] == 0x20 else { return false }
        return digitIndices.allSatisfy { bytes[$0] >= 0x30 && bytes[$0] <= 0x39 }
    }

    static func shortCycle(_ raw: String, includeYear: Bool = false) -> String {
        raw.components(separatedBy: " / ").map { part in
            let s = part.trimmingCharacters(in: .whitespacesAndNewlines)
            let utf8 = Array(s.utf8)
            guard isISOCyclePrefix(utf8) else { return s }
            // Keep every selected cycle when an event needs multiple runs.
            let datePrefix = includeYear ? String(s.prefix(10)) : String(s.dropFirst(5).prefix(5))
            let hour = String(s.dropFirst(11).prefix(2))
            return "\(datePrefix) \(hour)Z"
        }.joined(separator: " / ")
    }

    static func cycleHint(local: String, latest: String) -> String {
        let trimmedLocal = local.trimmingCharacters(in: .whitespacesAndNewlines)
        let trimmedLatest = latest.trimmingCharacters(in: .whitespacesAndNewlines)
        let shortLocal = shortCycle(trimmedLocal)
        let shortLatest = shortCycle(trimmedLatest)
        if !shortLocal.isEmpty && !shortLatest.isEmpty && trimmedLocal != trimmedLatest {
            let needYear = shortLocal == shortLatest
            let l = needYear ? shortCycle(trimmedLocal, includeYear: true) : shortLocal
            let r = needYear ? shortCycle(trimmedLatest, includeYear: true) : shortLatest
            return L10n.text("本次预测周期 \(l) / 最新发布周期 \(r)",
                             "Selected forecast cycle \(l) / Latest published cycle \(r)")
        }
        if !shortLocal.isEmpty {
            return L10n.text("本次预测周期 \(shortLocal)", "Selected forecast cycle \(shortLocal)")
        }
        if !shortLatest.isEmpty {
            return L10n.text("最新发布周期 \(shortLatest)", "Latest published cycle \(shortLatest)")
        }
        return ""
    }
}
