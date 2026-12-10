import CoreFoundation
import Foundation

enum ECReportProvenance {
    static func merged(_ report: [String: Any]) -> [String: Any] {
        var result = report["data_provenance"] as? [String: Any] ?? [:]
        for (key, value) in report["ecmwf_provenance"] as? [String: Any] ?? [:] where !(value is NSNull) {
            result[key] = value
        }
        return result
    }

    private static func strictBoolValue(_ value: Any?) -> Bool? {
        guard let number = value as? NSNumber,
              CFGetTypeID(number) == CFBooleanGetTypeID() else { return nil }
        return number.boolValue
    }

    static func rows(_ report: [String: Any], text: (String, String) -> String) -> [(String, String)] {
        let p = merged(report)
        let missing = text("未记录", "Not recorded")
        let semantics = p["cloud_semantics"] as? String ?? ""
        let clouds: String
        if semantics.hasPrefix("layer-hcc-mcc-lcc") {
            clouds = text("HCC/MCC/LCC + RH 垂直分配代理", "HCC/MCC/LCC + RH vertical allocation proxy")
        } else if semantics.hasPrefix("tcc-horizontal") {
            clouds = text("TCC + RH 代理（分层云量缺失）", "TCC + RH proxy (layer cloud cover unavailable)")
        } else {
            clouds = missing
        }
        let phase = (p["cloud_phase_semantics"] as? String).map {
            $0 == "unknown_without_model_level_clwc_ciwc"
                ? text("未知：缺少模型层液水和冰含量", "Unknown: model-level liquid/ice fields unavailable") : $0
        } ?? missing
        let gate = p["surface_weather_gate"] as? [String: Any]
        let weather = (gate?["status"] as? String).map {
            $0 == "unavailable"
                ? text("不可用：缺少能见度和降水率；不代表晴空", "Unavailable: no visibility/precipitation rate; not evidence of clear weather") : $0
        } ?? missing
        let reasons = (p["unsupported_reasons"] as? [String])?.map { reason in
            switch reason {
            case "unsupported_missing_model_level_cloud_fields":
                return text("缺少模型层云字段", "Model-level cloud fields unavailable")
            case "public_open_data_only_total_cloud_cover":
                return text("旧缓存仅含总云量", "Legacy cache contains total cloud cover only")
            default: return reason
            }
        }.joined(separator: " · ")
        let aerosol = (report["aerosol"] as? [String: Any])?["source"] as? String
            ?? (strictBoolValue(p["cams_cache_used"]) == true ? "CAMS" : missing)
        return [
            (text("云场来源", "Cloud source"), clouds),
            (text("云相限制", "Cloud phase limitation"), phase),
            (text("地面天气否决", "Surface-weather veto"), weather),
            (text("数据限制", "Data limitations"), reasons.flatMap { $0.isEmpty ? nil : $0 } ?? missing),
            (text("气溶胶来源", "Aerosol source"), aerosol),
        ]
    }
}
