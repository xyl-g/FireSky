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

    init(source: String, ready: Bool, old: Bool, verified: Bool, latest: Bool? = nil,
         missing: Int, policy: String = "", historicalLocalOnly: Bool = false,
         aerosolSource: String = "") {
        self.source = source
        self.ready = ready
        self.old = old
        self.verified = verified
        self.latest = latest ?? !old
        self.missing = missing
        self.policy = policy
        self.historicalLocalOnly = historicalLocalOnly
            || policy == "past-local-cache-only"
            || policy == "past_local_only"
        self.aerosolSource = aerosolSource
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
        return historicalLocalOnly ? "旧日期仅本地缓存 · \(base)" : base
    }
}
