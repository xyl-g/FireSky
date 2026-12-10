import Foundation

@main
struct ECProvenanceChecks {
    static func main() {
        let english: (String, String) -> String = { _, en in en }
        let missing = ECReportProvenance.rows([:], text: english)
        precondition(missing.allSatisfy { $0.1 == "Not recorded" })
        let report: [String: Any] = [
            "data_provenance": ["cloud_semantics": "tcc-horizontal", "cams_cache_used": true],
            "ecmwf_provenance": [
                "cloud_semantics": "layer-hcc-mcc-lcc-occupancy",
                "cams_cache_used": NSNull(),
                "cloud_phase_semantics": "unknown_without_model_level_clwc_ciwc",
                "unsupported_reasons": ["unsupported_missing_model_level_cloud_fields", "future_reason"],
                "surface_weather_gate": ["status": "unavailable"],
            ],
            "aerosol": ["source": "geos-fp-live"],
        ]
        let rows = ECReportProvenance.rows(report, text: english)
        precondition(rows[0].1.contains("HCC/MCC/LCC"))
        precondition(rows[1].1.contains("Unknown"))
        precondition(rows[2].1.contains("not evidence of clear weather"))
        precondition(rows[3].1.contains("future_reason"))
        precondition(rows[4].1 == "geos-fp-live")
        precondition(ECReportProvenance.merged(report)["cams_cache_used"] as? Bool == true)
        let legacy = ECReportProvenance.rows([
            "ecmwf_provenance": ["cloud_semantics": "tcc-horizontal-occupancy",
                "unsupported_reasons": ["public_open_data_only_total_cloud_cover"]],
        ], text: english)
        precondition(legacy[0].1.contains("layer cloud cover unavailable"))
        precondition(legacy[3].1.contains("Legacy cache"))
        // Regression: numeric 1 bridged via NSNumber must not masquerade as Bool true for cams_cache_used.
        let numericFlagRows = ECReportProvenance.rows([
            "data_provenance": ["cams_cache_used": NSNumber(value: 1)],
        ], text: english)
        precondition(numericFlagRows[4].1 == "Not recorded")
        print("EC provenance: layered/legacy/missing/precedence/aerosol checks passed")
    }
}
