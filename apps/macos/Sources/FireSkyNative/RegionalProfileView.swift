import CoreFoundation
import SwiftUI

struct RegionalProfileView: View {
    @EnvironmentObject private var store: Store
    let model: String
    let coordinate: GridCoordinate

    private var isMatchingTarget: Bool {
        store.regionalProfileModel == model && store.regionalProfileCoordinate == coordinate
    }

    private var section: JSONObject? {
        guard isMatchingTarget else { return nil }
        return store.regionalProfile
    }

    private var state: String {
        isMatchingTarget ? store.regionalProfileState : "idle"
    }

    private var fields: JSONObject {
        section?["fields"] as? JSONObject ?? [:]
    }

    private var distanceCount: Int {
        (section?["distances_km"] as? [Any])?.count ?? 0
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 8) {
                Text(L10n.text("\(model.uppercased()) 剖面", "\(model.uppercased()) Profile"))
                    .font(.system(size: 11, weight: .semibold))
                Spacer()
                if state == "loading" {
                    ProgressView().controlSize(.mini)
                } else {
                    Button {
                        store.queryRegionalProfile(model: model, coordinate: coordinate)
                    } label: {
                        Image(systemName: "arrow.clockwise")
                    }
                    .buttonStyle(.borderless)
                    .help(L10n.text("重新读取剖面", "Reload profile"))
                    .accessibilityLabel(L10n.text("重新读取 \(model.uppercased()) 剖面",
                                                  "Reload \(model.uppercased()) profile"))
                    .disabled(store.busy)
                }
            }
            switch state {
            case "loading":
                Text(L10n.text("正在读取所选网格的冻结剖面…", "Loading frozen profile for the selected cell…"))
                    .font(.system(size: 10)).foregroundStyle(.secondary)
            case "ready":
                if section != nil {
                    ready
                } else {
                    Text(L10n.text("点击“读取剖面”查看该网格的太阳方向大气诊断。",
                                   "Click Load Profile to view solar-path diagnostics for this cell."))
                        .font(.system(size: 10)).foregroundStyle(.secondary)
                }
            case "idle":
                Text(L10n.text("点击“读取剖面”查看该网格的太阳方向大气诊断。",
                               "Click Load Profile to view solar-path diagnostics for this cell."))
                    .font(.system(size: 10)).foregroundStyle(.secondary)
            default:
                Text(store.regionalProfileError.isEmpty
                     ? L10n.text("该网格没有可用剖面。", "No profile available for this cell.")
                     : store.regionalProfileError)
                    .font(.system(size: 10)).foregroundStyle(.red)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(8)
        .background(Color(nsColor: .controlBackgroundColor), in: RoundedRectangle(cornerRadius: 6))
    }

    private var ready: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 8) {
                if let time = section?["valid_time_local"] as? String {
                    Text(time.replacingOccurrences(of: "T", with: " "))
                        .font(.system(size: 9.5)).monospacedDigit().foregroundStyle(.secondary)
                }
                Spacer(minLength: 4)
                Text("\(distanceCount) \(L10n.text("距离样本", "samples"))")
                    .font(.system(size: 9)).foregroundStyle(.secondary).monospacedDigit()
            }
            let cloud = fields["cloud_fraction_percent"] as? [[Any]]
            let temperatures = fields["temperature_c"] as? [[Any]]
            HStack(spacing: 8) {
                metric(L10n.text("太阳高度", "Solar elev."), section?["solar_elevation_deg"], suffix: "°")
                metric(L10n.text("太阳方位", "Solar az."), section?["solar_azimuth_deg"], suffix: "°")
                metric(L10n.text("云量", "Cloud"), cloud?.reduce(0) { $0 + $1.count } ?? 0, suffix: "", digits: 0)
                metric(L10n.text("温度", "Temp."), temperatures?.reduce(0) { $0 + $1.count } ?? 0, suffix: "", digits: 0)
            }
            figureButton
        }
    }

    /// regional-7：区域网格距离×高度剖面图层（与单点共用 CrossSectionFigureView）。
    /// 图层与图例来自 profile_query 的 cross_section.fields（温度/RH/云量/地形/照明），
    /// 侧栏宽度不足以可读绘制，展开到弹出窗口查看。
    private var figureButton: some View {
        Button {
            store.showRegionalProfileFigure = true
        } label: {
            Label(L10n.text("展开剖面图层", "Open Profile Figure"), systemImage: "square.split.bottomrightquarter")
                .font(.system(size: 10, weight: .medium))
        }
        .buttonStyle(.borderless)
        .help(L10n.text("查看温度、湿度、云层、地形与照明剖面图层",
                        "Inspect temperature, humidity, cloud, terrain, and illumination profile layers"))
        .accessibilityLabel(L10n.text("展开 \(model.uppercased()) 网格剖面图层",
                                      "Open \(model.uppercased()) cell profile figure"))
        .popover(
            isPresented: Binding(
                get: { isMatchingTarget && section != nil && store.showRegionalProfileFigure },
                set: { store.showRegionalProfileFigure = $0 }
            ),
            arrowEdge: .trailing
        ) {
            VStack(alignment: .leading, spacing: 8) {
                HStack(alignment: .firstTextBaseline) {
                    Text(L10n.text("\(model.uppercased()) 网格剖面", "\(model.uppercased()) Cell Profile"))
                        .font(.system(size: 12, weight: .semibold))
                    Spacer()
                    Text(coordinate.label).font(.system(size: 10)).monospacedDigit().foregroundStyle(.secondary)
                }
                if let section {
                    CrossSectionFigureView(section: section)
                }
                Text(L10n.text(
                    "图层由 \(model.uppercased()) 冻结 profile_query 的剖面字段绘制；温度/RH/云量/地形/照明为该模式自身的场，缺测层不绘制、不解释为晴空。",
                    "Rendered from frozen \(model.uppercased()) profile_query fields (temperature, RH, cloud, terrain, illumination); missing layers are omitted and never treated as clear sky."
                ))
                    .font(.system(size: 9)).foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .padding(12)
            .frame(width: 740, alignment: .topLeading)
        }
    }

    private func metric(_ title: String, _ value: Any?, suffix: String, digits: Int = 1) -> some View {
        VStack(alignment: .leading, spacing: 1) {
            Text(title).font(.system(size: 8)).foregroundStyle(.secondary).lineLimit(1)
            Text(format(value, digits: digits) + suffix).font(.system(size: 10, weight: .medium)).monospacedDigit()
        }
        .frame(maxWidth: .infinity, alignment: .leading)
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
