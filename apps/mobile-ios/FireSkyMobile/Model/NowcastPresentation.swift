import CoreFoundation
import Foundation

struct NowcastProfileCell: Identifiable {
    let id: String
    let startKM: Double
    let endKM: Double
    let bottomKM: Double
    let topKM: Double
    let probability: Double?
}

struct NowcastPressureRow: Identifiable {
    let pressure: Int
    let heightKM: Double
    var id: Int { pressure }
}

struct NowcastProfileStats {
    let present: Bool
    let validTimeText: String?
    let statusLabel: String
    let sampleText: String
    let unknownCount: Int?
    let coverageText: String
    let pressureCount: Int
    let bands: [String]
    let pressureRows: [NowcastPressureRow]
}

struct NowcastPresentation {
    let report: [String: Any]?
    var observation: [String: Any] { report?["nowcast"] as? [String: Any] ?? [:] }
    var qualityComponents: [String: Any] { report?["quality_components"] as? [String: Any] ?? [:] }
    var aod: AODSummary { AODSummary.reading(reports: report.map { [$0] } ?? []) }

    static let metrics = [
        ("near_cloud_ratio", "近场云量", "观测点附近卫星云覆盖"),
        ("far_cloud_ratio", "远场云量", "太阳方向远场云覆盖"),
        ("cloud_blanket_score", "云幕", "光学观测 · 卫星云幕评分"),
        ("cloud_texture_score", "纹理", "光学观测 · 卫星云顶纹理"),
        ("horizon_clearance_score", "地平线通透", "光学观测 · 地平线通透度"),
        ("satellite_low_cloud_state", "低云状态", "卫星校准与垂直先验"),
        ("cloud_type_label", "多光谱云类", "桌面实况未计算 · HSD 通道不产生云类概率"),
        ("satellite_motion_quality", "运动质量", "卫星云体运动状态"),
        ("geometric_path_blocking_risk", "光路阻塞风险", "太阳入射路径"),
        ("calibrated_sample_coverage_ratio", "采样覆盖率", "卫星有效采样比例"),
        ("confidence", "实况支持度", "卫星反演支持 · 非命中概率"),
        ("effective_convective_risk", "区域对流风险", "雷达有效值 · 非事件概率"),
        ("effective_path_blocking_risk", "雷达有效光路风险", "雷达有效值 · 光路约束风险"),
        ("convective_score_ceiling", "对流顶棚", "评分顶棚 · 约束封顶上限"),
        ("aod", "AOD 550", "气溶胶光学厚度"),
    ]

    var lagrangianTrendKPerHour: Double? {
        Self.number(observation["lagrangian_b13_trend_k_per_hour"])
    }

    var lagrangianTrendText: String {
        guard let trend = lagrangianTrendKPerHour else { return "—" }
        return String(format: "%+.2f K/h", trend)
    }

    var horizonGapScore: Double? {
        Self.number(observation["horizon_gap_score"] ?? qualityComponents["horizon_gap_score"])
    }

    var overcastShadowFactor: Double? {
        Self.number(observation["overcast_shadow_factor"] ?? qualityComponents["overcast_shadow_factor"])
    }

    func value(_ key: String) -> String {
        if key == "aod" { return aod.value }
        if key == "satellite_motion_quality" {
            guard let value = observation[key] as? String else { return "—" }
            switch value {
            case "observation": return L10n.text("原始观测", "Observed")
            case "strong": return L10n.text("可靠", "Strong")
            case "decayed": return L10n.text("已衰减", "Decayed")
            case "unknown": return L10n.text("未知", "Unknown")
            case "diagnostic-only": return L10n.text("仅供诊断", "Diagnostic only")
            default: return value
            }
        }
        if key == "satellite_low_cloud_state" {
            guard let value = observation[key] as? String else { return "—" }
            switch value {
            case "detected": return L10n.text("检测到低云", "Low cloud detected")
            case "clear": return L10n.text("无低云", "No low cloud")
            case "unknown": return L10n.text("未知", "Unknown")
            default: return value
            }
        }
        if key == "cloud_type_label" {
            guard !observation.isEmpty else { return "—" }
            let label = observation[key] as? String ?? ""
            return label.isEmpty ? L10n.text("未计算", "Not computed") : label
        }
        guard let value = Self.number(observation[key]) else { return "—" }
        switch key {
        case "near_cloud_ratio", "far_cloud_ratio", "geometric_path_blocking_risk",
             "calibrated_sample_coverage_ratio", "confidence", "convective_score_ceiling",
             "radar_reliability_score", "radar_local_precip_ratio", "radar_path_precip_ratio",
             "cloud_blanket_score", "cloud_texture_score", "horizon_clearance_score",
             "effective_convective_risk", "effective_path_blocking_risk",
             "horizon_gap_score", "overcast_shadow_factor":
            let pct = value * 100.0
            let cleanPct = abs(pct) < 0.5 ? 0.0 : pct
            return String(format: "%.0f%%", cleanPct)
        default:
            let clean = abs(value) < 0.005 ? 0.0 : value
            return String(format: "%.2f", clean)
        }
    }

    static func isUncomputedDisplayValue(_ value: String) -> Bool {
        value == "—" || value == "未计算" || value == "Not computed"
    }

    var profileStats: NowcastProfileStats {
        guard let profile = observation["satellite_vertical_profile"] as? [String: Any] else {
            return NowcastProfileStats(present: false, validTimeText: nil,
                                       statusLabel: L10n.text("不可用", "Unavailable"),
                                       sampleText: "—", unknownCount: nil, coverageText: "—",
                                       pressureCount: 0, bands: [], pressureRows: [])
        }
        let samples = profile["samples"] as? [[String: Any]] ?? []
        var maxHeight = 10_000.0
        var firstHeightByPressure: [Int: Double] = [:]
        for sample in samples {
            guard let sampleLevels = sample["levels"] as? [[String: Any]] else { continue }
            for level in sampleLevels {
                guard let height = Self.number(level["height_m"]), height >= 0 else { continue }
                if height > maxHeight { maxHeight = height }
                if let p = Self.number(level["pressure_hpa"]), (1.0...2000.0).contains(p) {
                    let key = Int(p.rounded())
                    if firstHeightByPressure[key] == nil {
                        firstHeightByPressure[key] = height
                    }
                }
            }
        }
        var seenPressures: Set<Int> = []
        let pressures: [Int] = ((profile["pressure_levels_hpa"] as? [Any]) ?? []).compactMap { raw in
            guard let p = Self.integer(raw, min: 1, max: 2000),
                  seenPressures.insert(p).inserted else { return nil }
            return p
        }
        let rows: [NowcastPressureRow] = pressures.enumerated().map { index, pressure in
            let height = firstHeightByPressure[pressure]
                ?? maxHeight * (0.08 + Double(index) / Double(max(1, pressures.count - 1)) * 0.84)
            return NowcastPressureRow(pressure: pressure, heightKM: height / 1000)
        }
        let status = profile["status"] as? String ?? "unavailable"
        let sampleCount = Self.integer(profile["sample_count"], min: 0, max: 1_000_000) ?? samples.count
        let usable = Self.integer(profile["usable_sample_count"], min: 0, max: 1_000_000) ?? sampleCount
        let unknown = Self.integer(profile["unknown_sample_count"], min: 0, max: 1_000_000)
        let coverage = Self.number(profile["coverage"]).flatMap { (0.0...1.0).contains($0) ? $0 : nil }
        let validTime = (profile["valid_time_utc"] as? String)
            .map { String($0.prefix(16)).replacingOccurrences(of: "T", with: " ") }
        return NowcastProfileStats(
            present: true,
            validTimeText: validTime,
            statusLabel: Self.profileStatusLabel(status),
            sampleText: "\(usable)/\(sampleCount)",
            unknownCount: unknown,
            coverageText: coverage.map { "\(Int(($0 * 100).rounded()))%" } ?? "—",
            pressureCount: pressures.count,
            bands: profile["bands"] as? [String] ?? [],
            pressureRows: rows
        )
    }

    static func profileStatusLabel(_ status: String) -> String {
        switch status {
        case "available": return L10n.text("完整覆盖", "Full coverage")
        case "partial_unknown": return L10n.text("部分未知", "Partial unknown")
        default: return L10n.text("不可用", "Unavailable")
        }
    }

    var profileBearing: Double? {
        let profile = observation["satellite_vertical_profile"] as? [String: Any]
        let samples = profile?["samples"] as? [[String: Any]] ?? []
        let bearings = Set(samples.compactMap { Self.number($0["bearing_deg"]) }).sorted()
        let section = report?["cross_section"] as? [String: Any]
        let steps = report?["steps"] as? [[String: Any]] ?? []
        let bestTime = report?["best_time_local"] as? String
        let best = bestTime.flatMap { time in steps.first { $0["valid_time_local"] as? String == time } }
        let diagnostic = steps.first {
            ForecastComparison.isStepValid($0) && Self.number($0["solar_azimuth_deg"]) != nil
        }
        let target = Self.number(section?["solar_azimuth_deg"]) ?? Self.number(best?["solar_azimuth_deg"])
            ?? Self.number(diagnostic?["solar_azimuth_deg"])
        if let target {
            return bearings.min { Self.angularDistance($0, target) < Self.angularDistance($1, target) }
        }
        return bearings.count == 1 ? bearings.first : nil
    }

    var profileBearingCaption: String {
        guard let bearing = profileBearing else {
            return L10n.text("卫星云层证据 · GFS 高度先验", "Satellite cloud evidence · GFS height prior")
        }
        let basis = report?["best_time_local"] as? String == nil
            ? L10n.text("诊断采样方位", "Diagnostic bearing")
            : L10n.text("峰值附近采样方位", "Peak-window bearing")
        return String(format: L10n.text("%@ %.1f° · 卫星证据 / GFS 高度先验",
                                        "%@ %.1f° · Satellite evidence / GFS height prior"),
                      basis, bearing)
    }

    var profileUnavailableReason: String {
        let profile = observation["satellite_vertical_profile"] as? [String: Any]
        let samples = profile?["samples"] as? [[String: Any]] ?? []
        if !samples.isEmpty && profileBearing == nil {
            return L10n.text("已有多方位卫星样本，但缺少太阳方位，无法选定剖面",
                             "Multi-bearing satellite samples exist, but solar azimuth is missing to select a section")
        }
        return profile?["reason"] as? String
            ?? L10n.text("暂无可绘制的冻结卫星剖面", "No frozen satellite profile available to plot")
    }

    var profileCells: [NowcastProfileCell] {
        guard let profile = observation["satellite_vertical_profile"] as? [String: Any],
              profile["status"] as? String != "unavailable" else { return [] }
        let rawSamples = profile["samples"] as? [[String: Any]] ?? []
        let bearing = profileBearing
        let bearings = Set(rawSamples.compactMap { Self.number($0["bearing_deg"]) })
        guard bearing != nil || bearings.count <= 1 else { return [] }
        let samples = rawSamples
            .filter { (Self.number($0["distance_km"]) ?? -1) >= 0 }
            .filter { sample in
                guard let bearing else { return true }
                guard let value = Self.number(sample["bearing_deg"]) else { return false }
                return Self.angularDistance(value, bearing) < 0.5
            }
            .sorted { Self.number($0["distance_km"])! < Self.number($1["distance_km"])! }
        var cells: [NowcastProfileCell] = []
        for (index, sample) in samples.enumerated() {
            let distance = Self.number(sample["distance_km"])!
            let before = index > 0 ? Self.number(samples[index - 1]["distance_km"])! : distance - 10
            let after = index + 1 < samples.count ? Self.number(samples[index + 1]["distance_km"])! : distance + 10
            let startKM = max(0, (before + distance) / 2)
            let endKM = max(startKM, (distance + after) / 2)
            let levels = (sample["levels"] as? [[String: Any]] ?? [])
                .filter { (Self.number($0["height_m"]) ?? -1) >= 0 }
                .sorted { Self.number($0["height_m"])! < Self.number($1["height_m"])! }
            for (layer, level) in levels.enumerated() {
                let height = Self.number(level["height_m"])!
                let lower = layer > 0 ? Self.number(levels[layer - 1]["height_m"])! : 0
                let upper = layer + 1 < levels.count ? Self.number(levels[layer + 1]["height_m"])! : height + 1000
                let bottomKM = max(0, (lower + height) / 2000)
                let topKM = max(bottomKM, (height + upper) / 2000)
                let retrieved = sample["status"] as? String == "retrieved" && level["status"] as? String != "unknown"
                let probability = retrieved ? Self.number(level["hsd_posterior_percent"] ?? level["cloud_probability_percent"]) : nil
                cells.append(NowcastProfileCell(
                    id: "\(index)-\(layer)", startKM: startKM, endKM: endKM,
                    bottomKM: bottomKM, topKM: topKM,
                    probability: probability.map { min(100, max(0, $0)) }
                ))
            }
        }
        return cells
    }

    var effectiveCrossSection: [String: Any]? {
        if let section = report?["cross_section"] as? [String: Any] {
            return section
        }
        let steps = report?["steps"] as? [[String: Any]] ?? []
        let bestTime = report?["best_time_local"] as? String
        let best = bestTime.flatMap { time in steps.first { $0["valid_time_local"] as? String == time } }
        if let section = best?["cross_section"] as? [String: Any], section["distances_km"] != nil {
            return section
        }
        return steps.compactMap { $0["cross_section"] as? [String: Any] }.first { $0["distances_km"] != nil }
    }

    private static func number(_ value: Any?) -> Double? {
        guard let value = value as? NSNumber,
              CFGetTypeID(value) != CFBooleanGetTypeID(),
              value.doubleValue.isFinite else { return nil }
        return value.doubleValue
    }

    private static func integer(_ value: Any?, min minVal: Int, max maxVal: Int) -> Int? {
        guard let raw = number(value) else { return nil }
        let rounded = raw.rounded()
        guard abs(raw - rounded) < 1e-6,
              rounded >= Double(minVal),
              rounded <= Double(maxVal) else { return nil }
        return Int(rounded)
    }

    private static func angularDistance(_ left: Double, _ right: Double) -> Double {
        let difference = abs((left - right).truncatingRemainder(dividingBy: 360))
        return min(difference, 360 - difference)
    }
}
