import CoreFoundation
import SwiftUI

struct FrozenProfileView: View {
    @EnvironmentObject private var store: Store
    let model: String
    let reload: () -> Void

    private var section: JSONObject? {
        guard store.frozenProfileModel == model else { return nil }
        return store.frozenProfile
    }

    private var fields: JSONObject {
        section?["fields"] as? JSONObject ?? [:]
    }

    private var distanceCount: Int {
        (section?["distances_km"] as? [Any])?.count ?? 0
    }

    private var state: String {
        store.frozenProfileModel == model ? store.frozenProfileState : "idle"
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 7) {
            HStack(spacing: 8) {
                Text(model == "satellite"
                     ? L10n.text("卫星冻结剖面", "Frozen Satellite Profile")
                     : L10n.text("\(model.uppercased()) 冻结剖面", "\(model.uppercased()) Frozen Profile"))
                    .font(.system(size: 11, weight: .semibold))
                Spacer()
                if state == "loading" {
                    ProgressView().controlSize(.mini)
                } else {
                    Button(action: reload) { Image(systemName: "arrow.clockwise") }
                        .buttonStyle(.borderless)
                        .help(L10n.text("重新读取剖面", "Reload profile"))
                        .disabled(store.busy)
                }
            }
            switch state {
            case "loading":
                Text(L10n.text("正在读取冻结剖面…", "Loading frozen profile…"))
                    .font(.system(size: 10)).foregroundStyle(.secondary)
            case "ready":
                if model == "satellite" { satelliteReady } else { modelReady }
            case "idle":
                Text(L10n.text("点击“读取冻结剖面”查看该结果的太阳方向诊断。",
                               "Click Load Frozen Profile to view solar-path diagnostics for this result."))
                    .font(.system(size: 10)).foregroundStyle(.secondary)
            default:
                Text(store.frozenProfileError.isEmpty
                     ? L10n.text("该结果没有可用剖面。", "No profile available for this result.")
                     : store.frozenProfileError)
                    .font(.system(size: 10)).foregroundStyle(.red)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(9)
        .background(Color(nsColor: .controlBackgroundColor), in: RoundedRectangle(cornerRadius: 6))
    }

    private var modelReady: some View {
        VStack(alignment: .leading, spacing: 5) {
            if let time = section?["valid_time_local"] as? String {
                Text(time.replacingOccurrences(of: "T", with: " "))
                    .font(.system(size: 10)).monospacedDigit()
            }
            HStack(spacing: 10) {
                metric(L10n.text("太阳高度", "Solar elev."), section?["solar_elevation_deg"], suffix: "°")
                metric(L10n.text("太阳方位", "Solar az."), section?["solar_azimuth_deg"], suffix: "°")
                Text(L10n.text("\(distanceCount) 个距离样本", "\(distanceCount) distance samples"))
                    .font(.system(size: 9)).foregroundStyle(.secondary)
            }
            let cloud = fields["cloud_fraction_percent"] as? [[Any]]
            let temperatures = fields["temperature_c"] as? [[Any]]
            HStack(spacing: 10) {
                metric(L10n.text("云量样本", "Cloud samples"), cloud?.reduce(0) { $0 + $1.count } ?? 0, suffix: "", digits: 0)
                metric(L10n.text("温度样本", "Temp. samples"), temperatures?.reduce(0) { $0 + $1.count } ?? 0, suffix: "", digits: 0)
            }
        }
    }

    private var satelliteReady: some View {
        let profile = section?["profile"] as? [JSONObject] ?? []
        let times = section?["source_times_utc"] as? [String] ?? []
        let distances = profile.compactMap { number($0["distance_km"]) }
        return VStack(alignment: .leading, spacing: 5) {
            Text(store.frozenProfileTime.replacingOccurrences(of: "T", with: " "))
                .font(.system(size: 10)).monospacedDigit()
            HStack(spacing: 10) {
                metric(L10n.text("采样数", "Samples"), section?["samples_count"], suffix: "", digits: 0)
                metric(L10n.text("剖面样本", "Profile pts"), profile.count, suffix: "", digits: 0)
                if let azimuth = number(profile.first?["solar_azimuth_deg"]) {
                    metric(L10n.text("太阳方位", "Solar az."), azimuth, suffix: "°")
                }
            }
            if let low = distances.min(), let high = distances.max() {
                Text(String(format: L10n.text("光路距离 %.0f–%.0f km", "Path distance %.0f–%.0f km"), low, high))
                    .font(.system(size: 9)).foregroundStyle(.secondary)
            }
            if !times.isEmpty {
                Text(L10n.text("卫星源时次 ", "Source scans ") + times.joined(separator: " · "))
                    .font(.system(size: 9)).foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private func metric(_ title: String, _ value: Any?, suffix: String, digits: Int = 1) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(title).font(.system(size: 8)).foregroundStyle(.secondary)
            Text(format(value, digits: digits) + suffix).font(.system(size: 10, weight: .medium)).monospacedDigit()
        }
    }

    private func number(_ value: Any?) -> Double? {
        if let value = value as? NSNumber,
           CFGetTypeID(value) != CFBooleanGetTypeID(),
           value.doubleValue.isFinite {
            return value.doubleValue
        }
        if let value = value as? Double, value.isFinite { return value }
        if let value = value as? Int { return Double(value) }
        return nil
    }

    private func format(_ value: Any?, digits: Int = 1) -> String {
        if let number = value as? NSNumber,
           CFGetTypeID(number) != CFBooleanGetTypeID(),
           number.doubleValue.isFinite {
            let safeDigits = min(max(digits, 0), 12)
            let rounded = safeDigits == 0 ? number.doubleValue.rounded() : number.doubleValue
            let clean = abs(rounded) < 0.5 * pow(10.0, -Double(safeDigits)) ? 0.0 : rounded
            return String(format: "%.*f", safeDigits, clean)
        }
        if let integer = value as? Int { return "\(integer)" }
        return "—"
    }
}
