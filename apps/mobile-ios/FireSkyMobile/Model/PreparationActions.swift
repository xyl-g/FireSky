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
            : L10n.text("下载缺失数据", "Download missing data")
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
        return source == "ecmwf"
            ? "EC"
            : source == "hsd"
                ? L10n.text("卫星帧", "Satellite frames")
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
                base = L10n.text("本地历史缓存不完整，无法联网补齐", "Historical cache incomplete; download unavailable")
            } else if !verified {
                base = L10n.text("已找到历史缓存，发布周期未核验", "Historical cache found; publication unverified")
            } else if !latest {
                base = L10n.text("已找到历史缓存，但存在较新发布周期", "Historical cache found; a newer cycle exists")
            } else {
                base = L10n.text("已找到历史缓存，发布周期已核验", "Historical cache found; publication verified")
            }
        } else {
            base = !ready
                ? (missing > 0
                    ? L10n.text("本次预测数据不完整", "Forecast data incomplete")
                    : L10n.text("尚未下载本次预测数据", "Forecast data not downloaded"))
                : updateAvailable
                    ? L10n.text("有新发布的数据可更新", "Newer data available")
                    : verified
                        ? L10n.text("发布周期已核验", "Publication verified")
                        : L10n.text("更新待核验", "Update pending verification")
        }
        return historicalLocalOnly
            ? L10n.text("旧日期仅本地缓存 · \(base)", "Past date local cache only · \(base)")
            : base
    }
}
