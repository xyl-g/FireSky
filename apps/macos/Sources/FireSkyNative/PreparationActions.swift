struct PreparationActions {
    enum Primary { case download, forecast }
    let ready: Bool
    let busy: Bool
    let hasSession: Bool

    var primary: Primary { ready ? .forecast : .download }
    var canDownload: Bool { hasSession && !busy }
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
    var aerosolSource: String = ""
    var localCycle: String = ""
    var latestCycle: String = ""
    var id: String { source }
    var title: String {
        if source == "cams" && aerosolSource == "geos-fp" { return "GEOS-FP" }
        return source == "ecmwf" ? "EC" : source == "hsd" ? "卫星帧" : source.uppercased()
    }
    var status: String { !ready ? "需下载" : old ? "可更新" : verified ? "已下载" : "待核验" }
    var detail: String {
        let base = !ready
            ? (missing > 0 ? "本次预测数据不完整" : "尚未下载本次预测数据")
            : old ? (verified ? "有新发布的数据可更新" : "非最新发布周期")
            : verified ? "发布周期已核验" : "更新待核验"
        let withPolicy = policy == "past-local-cache-only" ? "旧日期仅本地缓存 · \(base)" : base
        let cycleHint = Self.cycleHint(local: localCycle, latest: latestCycle)
        return cycleHint.isEmpty ? withPolicy : "\(withPolicy) · \(cycleHint)"
    }

    static func shortCycle(_ raw: String) -> String {
        let s = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard s.count >= 13 else { return s }
        // "2026-11-29T00:00:00Z" or "2026-11-29 00Z" -> "11-29 00Z"
        let monthDay = String(s.dropFirst(5).prefix(5))
        let hour = String(s.dropFirst(11).prefix(2))
        return "\(monthDay) \(hour)Z"
    }

    static func cycleHint(local: String, latest: String) -> String {
        let l = shortCycle(local)
        let r = shortCycle(latest)
        if !l.isEmpty && !r.isEmpty && l != r {
            return "本地 \(l) / 最新 \(r)"
        }
        if !l.isEmpty {
            return "周期 \(l)"
        }
        if !r.isEmpty {
            return "最新 \(r)"
        }
        return ""
    }
}
