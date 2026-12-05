struct PreparationActions {
    enum Primary { case download, forecast }
    let ready: Bool
    let busy: Bool
    let hasSession: Bool
    var historicalCacheMissing: Bool = false

    var primary: Primary { ready ? .forecast : .download }
    var canDownload: Bool { hasSession && !busy && !historicalCacheMissing }
    var downloadTitle: String { historicalCacheMissing ? "历史缓存不完整" : "下载缺失数据" }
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
    static func fromReport(_ dataset: [String: Any]) -> Self {
        let verified = dataset["verified"] as? Bool ?? false
        let latest = dataset["is_latest"] as? Bool ?? false
        let requested = (dataset["request_cycle"] as? String ?? "")
            .trimmingCharacters(in: .whitespacesAndNewlines)
        return Self(
            source: dataset["source"] as? String ?? "",
            ready: dataset["ready"] as? Bool ?? false,
            old: verified && !latest,
            verified: verified,
            latest: latest,
            missing: dataset["missing_count"] as? Int ?? 0,
            policy: dataset["policy"] as? String ?? "",
            historicalLocalOnly: dataset["historical_local_only"] as? Bool == true
                || dataset["policy"] as? String == "past-local-cache-only"
                || dataset["policy"] as? String == "past_local_only",
            aerosolSource: dataset["aerosol_source"] as? String ?? "",
            localCycle: requested.isEmpty ? dataset["latest_local_cycle"] as? String ?? "" : requested,
            latestCycle: dataset["latest_available_cycle_utc"] as? String ?? ""
        )
    }
    var id: String { source }
    var title: String {
        if source == "cams" && aerosolSource == "geos-fp" { return "GEOS-FP" }
        return source == "ecmwf" ? "EC" : source == "hsd" ? "卫星帧" : source.uppercased()
    }
    var needsCycleAgeConfirmation: Bool {
        ready && !historicalLocalOnly && (!verified || !latest)
    }
    var updateAvailable: Bool {
        ready && !historicalLocalOnly && verified && !latest
    }
    var status: String {
        if !ready { return historicalLocalOnly ? "历史缓存缺失" : "需下载" }
        if historicalLocalOnly { return "历史缓存" }
        return updateAvailable ? "可更新" : verified ? "已下载" : "待核验"
    }
    var detail: String {
        let base: String
        if historicalLocalOnly {
            if !ready {
                base = "本地历史缓存不完整，无法联网补齐"
            } else if !verified {
                base = "已找到历史缓存，发布周期未核验"
            } else if !latest {
                base = "已找到历史缓存，但存在较新发布周期"
            } else {
                base = "已找到历史缓存，发布周期已核验"
            }
        } else {
            base = !ready
                ? (missing > 0 ? "本次预测数据不完整" : "尚未下载本次预测数据")
                : updateAvailable ? "有新发布的数据可更新"
                : verified ? "发布周期已核验" : "更新待核验"
        }
        let withPolicy = historicalLocalOnly ? "旧日期仅本地缓存 · \(base)" : base
        let cycleHint = Self.cycleHint(local: localCycle, latest: latestCycle)
        return cycleHint.isEmpty ? withPolicy : "\(withPolicy) · \(cycleHint)"
    }

    static func shortCycle(_ raw: String) -> String {
        raw.components(separatedBy: " / ").map { part in
            let s = part.trimmingCharacters(in: .whitespacesAndNewlines)
            guard s.count >= 13 else { return s }
            // Keep every selected cycle when an event needs multiple runs.
            let monthDay = String(s.dropFirst(5).prefix(5))
            let hour = String(s.dropFirst(11).prefix(2))
            return "\(monthDay) \(hour)Z"
        }.joined(separator: " / ")
    }

    static func cycleHint(local: String, latest: String) -> String {
        let l = shortCycle(local)
        let r = shortCycle(latest)
        if !l.isEmpty && !r.isEmpty && l != r {
            return L10n.text("本次预测周期 \(l) / 最新发布周期 \(r)",
                             "Selected forecast cycle \(l) / Latest published cycle \(r)")
        }
        if !l.isEmpty {
            return L10n.text("本次预测周期 \(l)", "Selected forecast cycle \(l)")
        }
        if !r.isEmpty {
            return L10n.text("最新发布周期 \(r)", "Latest published cycle \(r)")
        }
        return ""
    }
}
