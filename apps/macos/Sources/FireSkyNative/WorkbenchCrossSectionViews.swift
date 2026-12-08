import SwiftUI

/// Cross-section grid parsed from the already-returned cross_section.fields payload
/// (engine/src/cross_section.rs). Nulls stay nil so missing cells are never drawn as clear sky.
struct CrossSectionData {
    let distances: [Double]
    let levels: [Int]
    let heights: [[Double?]]
    let temps: [[Double?]]
    let rh: [[Double?]]
    let amounts: [[Double?]]
    let effectiveCoverage: [[Double?]]
    let presence: [[Double?]]
    let fractions: [[Double?]]
    let familyCodes: [[Int]]
    let statuses: [[Int]]
    let pathTransmission: [[Double?]]
    let observerTransmission: [[Double?]]
    let sunlitFractions: [[Double?]]
    let layerBases: [[Double?]]
    let layerTops: [[Double?]]
    let terrain: [Double]
    let requiredASL: [Double]
    let targets: [JSONObject]

    init?(section: JSONObject) {
        let distances = (section["distances_km"] as? [Any])?.compactMap(number) ?? []
        guard !distances.isEmpty else { return nil }
        let fields = section["fields"] as? JSONObject ?? [:]
        let grid: (String) -> [[Double?]] = { key in
            ((fields[key] as? [[Any]]) ?? []).map { (row: [Any]) in
                row.map { ($0 as? NSNumber)?.doubleValue }
            }
        }
        let ints: (String) -> [[Int]] = { key in
            ((fields[key] as? [[Any]]) ?? []).map { (row: [Any]) in
                row.map { ($0 as? NSNumber)?.intValue ?? 0 }
            }
        }
        self.distances = distances
        self.levels = (section["pressure_levels_hpa"] as? [Any])?.compactMap { ($0 as? NSNumber)?.intValue } ?? []
        self.heights = grid("geopotential_height_asl_m")
        self.temps = grid("temperature_c")
        self.rh = grid("rh_percent")
        self.amounts = grid("cloud_amount")
        self.effectiveCoverage = grid("cloud_effective_coverage")
        self.presence = grid("cloud_presence")
        self.fractions = grid("cloud_fraction_percent")
        self.familyCodes = ints("pressure_family_code")
        self.statuses = ints("cloud_layer_status")
        self.pathTransmission = grid("cloud_path_transmission")
        self.observerTransmission = grid("observer_cloud_transmission")
        self.sunlitFractions = grid("cloud_sunlit_fraction")
        self.layerBases = grid("cloud_layer_base_asl_m")
        self.layerTops = grid("cloud_layer_top_asl_m")
        self.terrain = (section["terrain_elevation_asl_m"] as? [Any])?.compactMap(number) ?? []
        self.requiredASL = (section["required_illumination_base_asl_m"] as? [Any])?.compactMap(number) ?? []
        self.targets = section["theoretical_targets"] as? [JSONObject] ?? []
    }

    struct ColumnStratum {
        let baseASL: Double
        let topASL: Double
        let amount: Double
        let coverage: Double
        let status: Int
        let pathTransmission: Double?
        let observerTransmission: Double?

        var visualStrength: Double { glowStrength * coverage }

        var glowStrength: Double {
            guard status == 3, let incident = pathTransmission,
                  let returning = observerTransmission else { return 0 }
            return Swift.min(1, Swift.max(0, incident * returning))
        }
    }

    func scalar(_ grid: [[Double?]], _ sample: Int, _ level: Int) -> Double? {
        guard grid.indices.contains(sample), grid[sample].indices.contains(level) else { return nil }
        return grid[sample][level]
    }

    func integer(_ grid: [[Int]], _ sample: Int, _ level: Int) -> Int? {
        guard grid.indices.contains(sample), grid[sample].indices.contains(level) else { return nil }
        return grid[sample][level]
    }

    func columnStratum(sample: Int, family: Int) -> ColumnStratum? {
        let cloudyLevels = levels.indices.filter { level in
            guard integer(familyCodes, sample, level) == family else { return false }
            let amount = scalar(amounts, sample, level)
                ?? Swift.max(scalar(presence, sample, level) ?? 0,
                             (scalar(fractions, sample, level) ?? 0) / 100)
            return amount >= 0.06
        }
        guard !cloudyLevels.isEmpty else { return nil }

        let bases = cloudyLevels.compactMap { scalar(layerBases, sample, $0) }
        let tops = cloudyLevels.compactMap { scalar(layerTops, sample, $0) }
        let cellHeights = cloudyLevels.compactMap { scalar(heights, sample, $0) }
        guard let layerBase = bases.min() ?? cellHeights.min().map({ $0 - 700 }),
              let layerTop = tops.max() ?? cellHeights.max().map({ $0 + 700 }),
              layerTop > layerBase else { return nil }

        let amountMax = cloudyLevels.compactMap {
            scalar(amounts, sample, $0)
                ?? Swift.max(scalar(presence, sample, $0) ?? 0,
                             (scalar(fractions, sample, $0) ?? 0) / 100)
        }.max() ?? 0.2
        let coverage = Swift.min(1, Swift.max(0, cloudyLevels.compactMap {
            scalar(effectiveCoverage, sample, $0)
        }.max() ?? amountMax))
        let status = cloudyLevels.compactMap { integer(statuses, sample, $0) }.max() ?? 0
        var transmissionTotal = 0.0
        var transmissionWeight = 0.0
        for level in cloudyLevels {
            guard let lit = scalar(sunlitFractions, sample, level), lit > 0,
                  let transmission = scalar(pathTransmission, sample, level) else { continue }
            let amount = scalar(amounts, sample, level)
                ?? Swift.max(scalar(presence, sample, level) ?? 0,
                             (scalar(fractions, sample, level) ?? 0) / 100)
            let weight = Swift.max(0.06, amount) * lit
            transmissionTotal += transmission * weight
            transmissionWeight += weight
        }
        let pathTrans = transmissionWeight > 0 ? transmissionTotal / transmissionWeight : nil
        let observerTrans = cloudyLevels.compactMap {
            scalar(observerTransmission, sample, $0)
        }.min()
        return ColumnStratum(baseASL: layerBase, topASL: layerTop, amount: amountMax,
                             coverage: coverage, status: status, pathTransmission: pathTrans,
                             observerTransmission: observerTrans)
    }
}

struct WorkCrossSectionView: View {
    let section: JSONObject?
    let genusProxy: JSONObject?

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            if let section {
                CrossSectionFigureView(section: section, genusProxy: genusProxy)
            } else {
                Text("此结果没有可查询的冻结模式剖面。")
                    .font(.system(size: 10)).foregroundStyle(.secondary)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .contain)
        .accessibilityLabel("太阳方向大气剖面")
    }
}

/// 剖面缩放与交互状态容器；本机 CommandLineTools 无 SwiftUIMacros，使用 ObservableObject 代替 @State。
private final class CrossSectionZoomState: ObservableObject {
    @Published var scale = 1.0
    @Published var showIsobars = false
}

/// 悬停状态独立隔离在轻量 overlay 内，鼠标移动不再触发主剖面 Canvas 重绘与 JSON 重解析。
private final class CrossSectionHoverState: ObservableObject {
    @Published var distanceKM: Double? = nil
    @Published var onLeftHalf = false
}

/// 无 @Published 属性的稳定引用包装器，避免父视图随 hover 刷新整张主剖面 Canvas。
private final class CrossSectionHoverBox: ObservableObject {
    let state = CrossSectionHoverState()
}

private struct CrossSectionHoverTrackOverlay: View {
    let data: CrossSectionData
    @ObservedObject var hover: CrossSectionHoverState
    let plotWidth: CGFloat
    let plotHeight: CGFloat
    let viewportWidth: CGFloat
    let coordinateSpaceName: String
    let plotLeftMargin: Double
    let plotRightMargin: Double
    let plotTopMargin: Double
    let plotBottomOffset: Double

    var body: some View {
        GeometryReader { scrollProxy in
            Canvas { context, size in
                guard let hoverDistanceKM = hover.distanceKM else { return }
                let left = plotLeftMargin
                let right = size.width - plotRightMargin
                let top = plotTopMargin
                let bottom = size.height - plotBottomOffset
                guard bottom > top + 20, right > left + 20 else { return }
                let maxDistance = Swift.max(1.0, data.distances.last ?? 1.0)
                let hx = left + Swift.min(Swift.max(hoverDistanceKM, 0), maxDistance) / maxDistance * (right - left)
                var crosshair = Path()
                crosshair.move(to: CGPoint(x: hx, y: top))
                crosshair.addLine(to: CGPoint(x: hx, y: bottom))
                context.stroke(crosshair,
                               with: .color(Color.primary.opacity(0.45)),
                               style: StrokeStyle(lineWidth: 1.0, dash: [3, 3]))
            }
            .allowsHitTesting(false)
            .frame(width: plotWidth, height: plotHeight)
            .contentShape(Rectangle())
            .onContinuousHover { phase in
                switch phase {
                case .active(let location):
                    let left = plotLeftMargin
                    let right = Double(plotWidth) - plotRightMargin
                    let top = plotTopMargin
                    let bottom = Double(plotHeight) - plotBottomOffset
                    guard right > left + 10,
                          Double(location.x) >= left, Double(location.x) <= right,
                          Double(location.y) >= top, Double(location.y) <= bottom else {
                        hover.distanceKM = nil
                        return
                    }
                    let ratio = Swift.min(1.0, Swift.max(0.0, (Double(location.x) - left) / (right - left)))
                    let maxDist = Swift.max(1.0, data.distances.last ?? 1.0)
                    let viewportX = Double(scrollProxy.frame(in: .named(coordinateSpaceName)).minX) + Double(location.x)
                    hover.onLeftHalf = viewportX < Double(viewportWidth) * 0.5
                    hover.distanceKM = ratio * maxDist
                case .ended:
                    hover.distanceKM = nil
                @unknown default:
                    hover.distanceKM = nil
                }
            }
        }
        .frame(width: plotWidth, height: plotHeight)
    }
}

private struct CrossSectionHoverCardOverlay: View {
    let data: CrossSectionData
    @ObservedObject var hover: CrossSectionHoverState
    let plotLeftMargin: Double
    let plotRightMargin: Double
    let plotTopMargin: Double

    var body: some View {
        ZStack(alignment: hover.onLeftHalf ? .topTrailing : .topLeading) {
            Color.clear
            if let hoverDistance = hover.distanceKM {
                hoverOverlayCard(distanceKM: hoverDistance)
                    .padding(.leading, hover.onLeftHalf ? 0 : plotLeftMargin + 8)
                    .padding(.trailing, hover.onLeftHalf ? plotRightMargin + 8 : 0)
                    .padding(.top, plotTopMargin + 8)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: hover.onLeftHalf ? .topTrailing : .topLeading)
        .allowsHitTesting(false)
    }

    @ViewBuilder
    private func hoverOverlayCard(distanceKM: Double) -> some View {
        if let nearestIndex = data.distances.indices.min(by: {
            abs(data.distances[$0] - distanceKM) < abs(data.distances[$1] - distanceKM)
        }) {
            let sampleDist = data.distances[nearestIndex]
            let terrainText = data.terrain.indices.contains(nearestIndex)
                ? String(format: "%.0f m", data.terrain[nearestIndex]) : "—"
            let reqText = data.requiredASL.indices.contains(nearestIndex)
                ? String(format: "%.1f km", data.requiredASL[nearestIndex] / 1000) : "—"
            let presentStrata: [(Int, CrossSectionData.ColumnStratum)] = [1, 2, 3].compactMap { fam in
                guard let s = data.columnStratum(sample: nearestIndex, family: fam) else { return nil }
                return (fam, s)
            }
            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: 8) {
                    Text(String(format: "%.0f km", sampleDist))
                        .font(.system(size: 10.5, weight: .semibold))
                        .monospacedDigit()
                    Text("\(L10n.text("地形", "Terrain")) \(terrainText)")
                        .font(.system(size: 9.5))
                        .foregroundStyle(.secondary)
                        .monospacedDigit()
                    Text("\(L10n.text("受光基准", "Sunlit base")) \(reqText)")
                        .font(.system(size: 9.5))
                        .foregroundStyle(Color(red: 0.90, green: 0.58, blue: 0.20))
                        .monospacedDigit()
                }
                if presentStrata.isEmpty {
                    Text(L10n.text("该列无显著模式云层（缺测或低于阈值）", "No significant clouds (missing or below threshold)"))
                        .font(.system(size: 9.5))
                        .foregroundStyle(.secondary)
                } else {
                    ForEach(presentStrata, id: \.0) { fam, stratum in
                        let statusText = stratum.status == 3
                            ? L10n.text("理论受光候选", "Theoretical sunlit candidate")
                            : stratum.status == 2
                                ? L10n.text("达到受光但被遮挡", "Lit but occluded")
                                : L10n.text("地影区内", "In Earth shadow")
                        let statusColor: Color = stratum.glowStrength >= 0.5
                            ? Color(red: 0.96, green: 0.42, blue: 0.18)
                            : stratum.status == 2
                                ? Color(red: 0.88, green: 0.58, blue: 0.20)
                                : .secondary
                        let transmissionText = stratum.pathTransmission.map {
                            " · \(L10n.text("入射", "Incident")) \(Int(($0 * 100).rounded()))%"
                        } ?? ""
                        let returnText = stratum.observerTransmission.map {
                            " · \(L10n.text("返程云透过", "Return cloud")) \(Int(($0 * 100).rounded()))%"
                        } ?? L10n.text(" · 返程云遮挡未评估", " · Return cloud occlusion unavailable")
                        let familyText = fam == 1 ? "高" : fam == 2 ? "中" : "低"
                        HStack(spacing: 5) {
                            Circle().fill(statusColor).frame(width: 5.5, height: 5.5)
                            Text("\(familyText) \(String(format: "%.1f–%.1f km", stratum.baseASL / 1000, stratum.topASL / 1000))")
                                .font(.system(size: 9.5, weight: .medium))
                                .monospacedDigit()
                            Text("· \(statusText)\(transmissionText)\(returnText)")
                                .font(.system(size: 9.5))
                                .foregroundStyle(statusColor)
                        }
                    }
                }
            }
            .padding(.horizontal, 9)
            .padding(.vertical, 6)
            .fireSkySurface(role: .overlay, cornerRadius: 8)
        }
    }
}

/// 距离×高度剖面图层组件（regional-7，区域/单点共用，方案 :123-124）。
/// 图层：暮光天空渐变、地影区与受光走廊、连续平滑云层轮廓与火烧云受光云底辉光、
/// 可选温度/等压线、地形轮廓、观测点与主可烧云底视线；缺测层不绘制、不解释成晴空。
struct CrossSectionFigureView: View {
    let section: JSONObject
    let genusProxy: JSONObject?
    private let data: CrossSectionData?
    @Environment(\.colorScheme) private var scheme
    @StateObject private var zoom = CrossSectionZoomState()
    @StateObject private var hoverBox = CrossSectionHoverBox()
    private var zoomScale: Double {
        get { zoom.scale }
        nonmutating set { zoom.scale = newValue }
    }

    init(section: JSONObject, genusProxy: JSONObject? = nil) {
        self.section = section
        self.genusProxy = genusProxy
        self.data = CrossSectionData(section: section)
    }

    private let plotHeightFixed: CGFloat = 360
    private let plotLeftMargin: Double = 44
    private let plotTopMargin: Double = 14
    private let plotBottomOffset: Double = 24

    private var plotRightMargin: Double { zoom.showIsobars ? 50 : 16 }

    private struct ColumnStratum {
        let baseASL: Double
        let topASL: Double
        let amount: Double
        let coverage: Double
        let status: Int
        let pathTransmission: Double?
        let observerTransmission: Double?

        var visualStrength: Double { glowStrength * coverage }

        var glowStrength: Double {
            guard status == 3, let incident = pathTransmission,
                  let returning = observerTransmission else { return 0 }
            return Swift.min(1, Swift.max(0, incident * returning))
        }
    }

    private struct CloudRunPoint {
        let sampleIndex: Int
        let cx: Double
        let topY: Double
        let bottomY: Double
        let stratum: ColumnStratum
    }

    private struct BurnableTargetFocus {
        let distanceKM: Double
        let baseASL: Double
    }

    private struct TakeawaySummary {
        let text: String
        let status: Int // 3 = weakly attenuated candidate, 2 = limited/unknown, 0 = none
    }

    private var canvasAccessibilityLabel: String {
        guard let data else { return L10n.text("大气剖面图不可用", "Atmospheric cross-section unavailable") }
        let low = Int(data.terrain.min() ?? 0)
        let high = Int(data.terrain.max() ?? 0)
        return L10n.text(
            "大气剖面图，\(data.distances.count) 个距离采样点，\(data.levels.count) 个气压层，地形高度 \(low) 至 \(high) 米，\(data.targets.count) 个目标云层标记",
            "Atmospheric cross-section, \(data.distances.count) distance samples, \(data.levels.count) pressure levels, terrain \(low)–\(high) m, \(data.targets.count) target markers"
        )
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 7) {
            if let data {
                takeawayBanner(for: data)
                plotControls
                GeometryReader { geometry in
                    let plotWidth = geometry.size.width * CGFloat(zoomScale)
                    let plotHeight = geometry.size.height
                    ScrollView(.horizontal) {
                        Canvas { context, size in
                            draw(context: context,
                                 size: size,
                                 data: data,
                                 scale: zoomScale,
                                 showIsobars: zoom.showIsobars)
                        }
                        .frame(width: plotWidth, height: plotHeight)
                        .overlay {
                            CrossSectionHoverTrackOverlay(
                                data: data,
                                hover: hoverBox.state,
                                plotWidth: plotWidth,
                                plotHeight: plotHeight,
                                viewportWidth: geometry.size.width,
                                coordinateSpaceName: "crossSectionViewport",
                                plotLeftMargin: plotLeftMargin,
                                plotRightMargin: plotRightMargin,
                                plotTopMargin: plotTopMargin,
                                plotBottomOffset: plotBottomOffset
                            )
                        }
                    }
                    .coordinateSpace(name: "crossSectionViewport")
                    .frame(height: plotHeight)
                    .scrollIndicators(zoomScale > 1 ? .automatic : .hidden)
                    .overlay {
                        CrossSectionHoverCardOverlay(
                            data: data,
                            hover: hoverBox.state,
                            plotLeftMargin: plotLeftMargin,
                            plotRightMargin: plotRightMargin,
                            plotTopMargin: plotTopMargin
                        )
                    }
                }
                .frame(height: plotHeightFixed)
                .accessibilityLabel(canvasAccessibilityLabel)
                .accessibilityHint(L10n.text("使用放大和缩小按钮查看细节，或选择适配窗口恢复完整剖面。",
                                             "Use zoom buttons for detail or reset to fit the full cross-section."))
                .accessibilityAdjustableAction { direction in
                    switch direction {
                    case .increment: zoomScale = Swift.min(2.5, zoomScale + 0.25)
                    case .decrement: zoomScale = Swift.max(1, zoomScale - 0.25)
                    @unknown default: break
                    }
                }
                .accessibilityValue("\(Int((zoomScale * 100).rounded()))%")
                legend
                genusSummary
                targetStrip(data.targets)
            } else {
                Text(L10n.text("后端未返回可绘制的剖面字段；可在诊断中查看理论目标与照明基准。",
                               "No cross-section grid returned; inspect theoretical targets and illumination baseline in diagnostics."))
                    .font(.system(size: 10)).foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity, minHeight: 120, alignment: .center)
            }
        }
    }

    // MARK: takeaway & controls

    private func takeawayBanner(for data: CrossSectionData) -> some View {
        let summary = buildTakeaway(for: data)
        let accent: Color = summary.status == 3
            ? Color(red: 0.96, green: 0.42, blue: 0.18)
            : summary.status == 2
                ? Color(red: 0.86, green: 0.56, blue: 0.20)
                : .secondary
        let iconName = summary.status == 3 ? "sun.horizon.fill"
            : summary.status == 2 ? "cloud.sun" : "sun.min"
        return HStack(spacing: 6) {
            Image(systemName: iconName)
                .font(.system(size: 11, weight: .semibold))
                .foregroundStyle(accent)
            Text(summary.text)
                .font(.system(size: 11, weight: .medium))
                .foregroundStyle(.primary)
                .lineLimit(1)
                .truncationMode(.tail)
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 6)
        .background(
            accent.opacity(summary.status == 0 ? 0.06 : (scheme == .dark ? 0.14 : 0.09)),
            in: RoundedRectangle(cornerRadius: 7)
        )
        .overlay {
            RoundedRectangle(cornerRadius: 7)
                .stroke(accent.opacity(summary.status == 0 ? 0.18 : 0.36), lineWidth: 0.9)
        }
        .accessibilityElement(children: .combine)
    }

    private func buildTakeaway(for data: CrossSectionData) -> TakeawaySummary {
        let azText = number(section["solar_azimuth_deg"]).map { String(format: "%.0f°", $0) } ?? "—"
        let elText = number(section["solar_elevation_deg"]).map { String(format: "%.1f°", $0) } ?? "—"
        let solarPrefix = L10n.text("太阳方位 \(azText) · 仰角 \(elText)", "Sun Az \(azText) · El \(elText)")

        var litDistances: [Double] = []
        var litBasesM: [Double] = []
        var litFamilies = Set<Int>()
        var hasOccluded = false

        for i in data.distances.indices {
            for family in 1...3 {
                guard let stratum = columnStratum(data: data, sample: i, family: family) else { continue }
                if stratum.glowStrength >= 0.5 {
                    litDistances.append(data.distances[i])
                    litBasesM.append(stratum.baseASL)
                    litFamilies.insert(family)
                } else if stratum.status == 2 || stratum.status == 3 {
                    hasOccluded = true
                }
            }
        }

        if !litDistances.isEmpty,
           let minDist = litDistances.min(), let maxDist = litDistances.max(),
           let minBase = litBasesM.min(), let maxBase = litBasesM.max() {
            let familyNamesZh = [3, 2, 1].filter { litFamilies.contains($0) }.map { familyShortZh($0) }.joined(separator: "/")
            let familyNamesEn = [3, 2, 1].filter { litFamilies.contains($0) }.map { familyShortEn($0) }.joined(separator: "/")
            let distText = abs(maxDist - minDist) < 1
                ? String(format: "%.0f", minDist)
                : String(format: "%.0f–%.0f", minDist, maxDist)
            let baseText = abs(maxBase - minBase) < 150
                ? String(format: "%.1f", minBase / 1000)
                : String(format: "%.1f–%.1f", minBase / 1000, maxBase / 1000)
            let detail = L10n.text(
                "约 \(distText) km 处\(familyNamesZh)云体为受光候选（云底 \(baseText) km）；剖面路径衰减较小",
                "\(familyNamesEn) base at ~\(distText) km (\(baseText) km ASL) is a sunlit candidate with limited sampled-path attenuation"
            )
            return TakeawaySummary(text: "\(solarPrefix) · \(detail)", status: 3)
        } else if hasOccluded {
            let detail = L10n.text(
                "云体至少部分达到理论受光高度，但存在路径衰减、几何遮挡或诊断缺失，不能据此判为可见火烧云",
                "Clouds partly reach theoretical sunlit altitude; attenuation, geometric occlusion or missing diagnostics prevent a visible fire-sky conclusion"
            )
            return TakeawaySummary(text: "\(solarPrefix) · \(detail)", status: 2)
        } else {
            let detail = L10n.text(
                "沿太阳方向暂无达到理论受光高度的云体候选",
                "No cloud candidates reach theoretical sunlit altitude along this section"
            )
            return TakeawaySummary(text: "\(solarPrefix) · \(detail)", status: 0)
        }
    }

    private var plotControls: some View {
        let elevation = diagnosticValue(section["solar_elevation_deg"], digits: 1, suffix: "°")
        let azimuth = diagnosticValue(section["solar_azimuth_deg"], digits: 1, suffix: "°")
        let radius = diagnosticValue(section["analysis_radius_km"], digits: 1, suffix: " km")
        let validTime = timeLabel(section["valid_time_local"] as? String)
        return HStack(spacing: 8) {
            HStack(spacing: 8) {
                telemetryPill(L10n.text("仰角", "El"), elevation)
                telemetryPill(L10n.text("方位", "Az"), azimuth)
                telemetryPill(L10n.text("范围", "Range"), radius)
                telemetryPill(L10n.text("时次", "Time"), validTime)
            }
            .lineLimit(1)
            Spacer(minLength: 6)
            Button {
                zoom.showIsobars.toggle()
            } label: {
                HStack(spacing: 4) {
                    Image(systemName: "waveform.path")
                        .font(.system(size: 10, weight: .medium))
                    Text(L10n.text("等压线", "Isobars"))
                        .font(.system(size: 10.5, weight: .medium))
                }
                .padding(.horizontal, 8)
                .padding(.vertical, 3.5)
                .foregroundStyle(zoom.showIsobars ? coolAccent : Color.secondary)
                .background(
                    zoom.showIsobars ? coolAccent.opacity(scheme == .dark ? 0.22 : 0.14) : Color.secondary.opacity(0.08),
                    in: Capsule()
                )
                .overlay {
                    Capsule().stroke(
                        zoom.showIsobars ? coolAccent.opacity(0.50) : Color.secondary.opacity(0.22),
                        lineWidth: 0.9
                    )
                }
            }
            .buttonStyle(.borderless)
            .help(L10n.text("显示或隐藏等压/温度参考线", "Toggle pressure/temperature reference lines"))
            .accessibilityLabel(L10n.text("等压线", "Isobars"))
            .accessibilityValue(zoom.showIsobars ? L10n.text("已开启", "On") : L10n.text("已关闭", "Off"))

            HStack(spacing: 2) {
                Text("\(Int((zoomScale * 100).rounded()))%")
                    .font(.system(size: 10.5, weight: .medium).monospacedDigit())
                    .foregroundStyle(.secondary)
                    .frame(width: 36, alignment: .trailing)
                    .accessibilityLabel(L10n.text("剖面缩放", "Cross-section zoom"))
                    .accessibilityValue("\(Int((zoomScale * 100).rounded()))%")
                Button {
                    zoomScale = Swift.max(1, zoomScale - 0.25)
                } label: {
                    Image(systemName: "minus.magnifyingglass").frame(width: 22, height: 22)
                }
                .buttonStyle(.borderless)
                .help(L10n.text("缩小剖面", "Zoom out"))
                .accessibilityLabel(L10n.text("缩小剖面", "Zoom out"))
                .disabled(zoomScale <= 1)
                Button {
                    zoomScale = Swift.min(2.5, zoomScale + 0.25)
                } label: {
                    Image(systemName: "plus.magnifyingglass").frame(width: 22, height: 22)
                }
                .buttonStyle(.borderless)
                .help(L10n.text("放大剖面", "Zoom in"))
                .accessibilityLabel(L10n.text("放大剖面", "Zoom in"))
                .disabled(zoomScale >= 2.5)
                Button {
                    zoomScale = 1
                } label: {
                    Image(systemName: "arrow.counterclockwise").frame(width: 22, height: 22)
                }
                .buttonStyle(.borderless)
                .help(L10n.text("适配窗口", "Reset zoom"))
                .accessibilityLabel(L10n.text("适配窗口", "Reset zoom"))
                .disabled(zoomScale == 1)
            }
        }
    }

    private func telemetryPill(_ label: String, _ value: String) -> some View {
        HStack(spacing: 3) {
            Text(label)
                .font(.system(size: 9.5))
                .foregroundStyle(.secondary)
            Text(value)
                .font(.system(size: 10, weight: .medium))
                .monospacedDigit()
                .foregroundStyle(.primary)
        }
        .padding(.horizontal, 7)
        .padding(.vertical, 3)
        .background(.quaternary.opacity(0.40), in: Capsule())
        .overlay { Capsule().stroke(.secondary.opacity(0.18), lineWidth: 0.7) }
    }

    @ViewBuilder
    private var genusSummary: some View {
        if let genusProxy {
            let label = genusProxy["label"] as? String ?? "unknown"
            let compatible = (genusProxy["compatible_genera"] as? [String] ?? [])
                .map(genusLabel).joined(separator: "、")
            let candidates = genusCandidates(genusProxy["candidate_scores"])
            let confText: String = {
                guard let confidence = genusProxy["confidence"] as? NSNumber,
                      confidence.doubleValue.isFinite else { return "" }
                return " \(Int((confidence.doubleValue * 100).rounded()))%"
            }()
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                Image(systemName: "cloud").foregroundStyle(coolAccent).font(.system(size: 10.5))
                Text("云属代理").font(.system(size: 10, weight: .semibold))
                if label != "unknown" {
                    Text("\(genusLabel(label))\(confText)").font(.system(size: 10, weight: .semibold))
                } else {
                    Text(compatible.isEmpty ? "云属未定" : "云属未定 · 兼容：\(compatible)")
                        .font(.system(size: 10, weight: .medium))
                }
                if let candidates {
                    Text("· 候选：\(candidates)")
                        .font(.system(size: 9.5))
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                        .truncationMode(.tail)
                }
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 9)
            .padding(.vertical, 5)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Color.secondary.opacity(0.055), in: RoundedRectangle(cornerRadius: 6))
            .help("依据压力层、相态与云层几何的模型代理，不代表卫星或人工云属观测。")
            .accessibilityElement(children: .combine)
        }
    }

    private func genusCandidates(_ scores: Any?) -> String? {
        guard let scores = scores as? JSONObject else { return nil }
        let ranked = scores.sorted {
            (($0.value as? NSNumber)?.doubleValue ?? -1) > (($1.value as? NSNumber)?.doubleValue ?? -1)
        }
        let labels = ranked.prefix(3).compactMap { key, value -> String? in
            guard let score = value as? NSNumber, score.doubleValue.isFinite else { return nil }
            return "\(genusLabel(key)) \(Int((score.doubleValue * 100).rounded()))%"
        }
        return labels.isEmpty ? nil : labels.joined(separator: " · ")
    }

    // MARK: stratum & geometry helpers

    private func scalar(_ grid: [[Double?]], _ sample: Int, _ level: Int) -> Double? {
        guard grid.indices.contains(sample), grid[sample].indices.contains(level) else { return nil }
        return grid[sample][level]
    }

    private func integer(_ grid: [[Int]], _ sample: Int, _ level: Int) -> Int? {
        guard grid.indices.contains(sample), grid[sample].indices.contains(level) else { return nil }
        return grid[sample][level]
    }

    private func columnStratum(data: CrossSectionData, sample: Int, family: Int) -> ColumnStratum? {
        let cloudyLevels = data.levels.indices.filter { level in
            guard integer(data.familyCodes, sample, level) == family else { return false }
            let amount = scalar(data.amounts, sample, level)
                ?? Swift.max(scalar(data.presence, sample, level) ?? 0,
                             (scalar(data.fractions, sample, level) ?? 0) / 100)
            return amount >= 0.06
        }
        guard !cloudyLevels.isEmpty else { return nil }

        let bases = cloudyLevels.compactMap { scalar(data.layerBases, sample, $0) }
        let tops = cloudyLevels.compactMap { scalar(data.layerTops, sample, $0) }
        let heights = cloudyLevels.compactMap { scalar(data.heights, sample, $0) }
        guard let layerBase = bases.min() ?? heights.min().map({ $0 - 700 }),
              let layerTop = tops.max() ?? heights.max().map({ $0 + 700 }),
              layerTop > layerBase else { return nil }

        let amountMax = cloudyLevels.compactMap {
            scalar(data.amounts, sample, $0)
                ?? Swift.max(scalar(data.presence, sample, $0) ?? 0,
                             (scalar(data.fractions, sample, $0) ?? 0) / 100)
        }.max() ?? 0.2
        let coverage = Swift.min(1, Swift.max(0, cloudyLevels.compactMap {
            scalar(data.effectiveCoverage, sample, $0)
        }.max() ?? amountMax))
        let status = cloudyLevels.compactMap { integer(data.statuses, sample, $0) }.max() ?? 0
        var transmissionTotal = 0.0
        var transmissionWeight = 0.0
        for level in cloudyLevels {
            guard let lit = scalar(data.sunlitFractions, sample, level), lit > 0,
                  let transmission = scalar(data.pathTransmission, sample, level) else { continue }
            let amount = scalar(data.amounts, sample, level)
                ?? Swift.max(scalar(data.presence, sample, level) ?? 0,
                             (scalar(data.fractions, sample, level) ?? 0) / 100)
            let weight = Swift.max(0.06, amount) * lit
            transmissionTotal += transmission * weight
            transmissionWeight += weight
        }
        let pathTransmission = transmissionWeight > 0 ? transmissionTotal / transmissionWeight : nil
        let observerTransmission = cloudyLevels.compactMap {
            scalar(data.observerTransmission, sample, $0)
        }.min()
        return ColumnStratum(baseASL: layerBase, topASL: layerTop, amount: amountMax,
                             coverage: coverage, status: status, pathTransmission: pathTransmission,
                             observerTransmission: observerTransmission)
    }

    private func familyShortZh(_ family: Int) -> String {
        switch family {
        case 1: return "高"
        case 2: return "中"
        default: return "低"
        }
    }

    private func familyShortEn(_ family: Int) -> String {
        switch family {
        case 1: return "High"
        case 2: return "Mid"
        default: return "Low"
        }
    }

    private func midpoint(_ a: CGPoint, _ b: CGPoint) -> CGPoint {
        CGPoint(x: (a.x + b.x) * 0.5, y: (a.y + b.y) * 0.5)
    }

    private func smoothOpenCurve(points: [CGPoint]) -> Path {
        var path = Path()
        guard let first = points.first else { return path }
        path.move(to: first)
        guard points.count > 1 else { return path }
        if points.count == 2 {
            path.addLine(to: points[1])
            return path
        }
        path.addLine(to: midpoint(points[0], points[1]))
        for idx in 1 ..< (points.count - 1) {
            path.addQuadCurve(to: midpoint(points[idx], points[idx + 1]), control: points[idx])
        }
        path.addLine(to: points[points.count - 1])
        return path
    }

    private func appendSmoothSegment(to path: inout Path, points: [CGPoint]) {
        guard points.count > 1 else { return }
        if points.count == 2 {
            path.addLine(to: points[1])
            return
        }
        path.addLine(to: midpoint(points[0], points[1]))
        for idx in 1 ..< (points.count - 1) {
            path.addQuadCurve(to: midpoint(points[idx], points[idx + 1]), control: points[idx])
        }
        path.addLine(to: points[points.count - 1])
    }

    private func cloudSilhouettePath(run: [CloudRunPoint], left: Double, right: Double, columnSpan: Double) -> (closed: Path, topEdge: Path, bottomEdge: Path, leftX: Double, rightX: Double) {
        let taper = Swift.min(columnSpan * 0.45, (right - left) * 0.06)
        let first = run[0]
        let last = run[run.count - 1]
        let leftX = Swift.max(left, first.cx - taper)
        let rightX = Swift.min(right, last.cx + taper)
        let leftMidY = (first.topY + first.bottomY) * 0.5
        let rightMidY = (last.topY + last.bottomY) * 0.5

        var topPts: [CGPoint] = [CGPoint(x: leftX, y: leftMidY)]
        for p in run { topPts.append(CGPoint(x: p.cx, y: p.topY)) }
        topPts.append(CGPoint(x: rightX, y: rightMidY))

        var botPts: [CGPoint] = [CGPoint(x: rightX, y: rightMidY)]
        for p in run.reversed() { botPts.append(CGPoint(x: p.cx, y: p.bottomY)) }
        botPts.append(CGPoint(x: leftX, y: leftMidY))

        var closed = Path()
        closed.move(to: topPts[0])
        appendSmoothSegment(to: &closed, points: topPts)
        appendSmoothSegment(to: &closed, points: botPts)
        closed.closeSubpath()

        let topEdge = smoothOpenCurve(points: topPts)
        let bottomEdge = smoothOpenCurve(points: botPts.reversed())
        return (closed, topEdge, bottomEdge, leftX, rightX)
    }

    // MARK: drawing

    private func draw(context: GraphicsContext, size: CGSize, data: CrossSectionData,
                      scale: Double, showIsobars: Bool) {
        let left = plotLeftMargin
        let right = size.width - (showIsobars ? 50.0 : 16.0)
        let top = plotTopMargin
        let bottom = size.height - plotBottomOffset
        guard bottom > top + 20, right > left + 20 else { return }

        let maxHeight = 18_000.0
        let strokeScale = CGFloat(scale)
        let labelSize = CGFloat(Swift.min(13, Swift.max(9.5, 9.5 * scale)))
        let maxDistance = Swift.max(1, data.distances.last ?? 1)
        let x = { (distance: Double) in left + Swift.min(Swift.max(distance, 0), maxDistance) / maxDistance * (right - left) }
        let y = { (height: Double) in top + (1 - Swift.min(Swift.max(height, 0), maxHeight) / maxHeight) * (bottom - top) }

        let plotRect = CGRect(x: left, y: top, width: right - left, height: bottom - top)
        let plotPath = Path(roundedRect: plotRect, cornerRadius: 10)
        let hasRequired = data.requiredASL.count == data.distances.count
        let reqPoints: [CGPoint] = hasRequired
            ? data.distances.indices.map { CGPoint(x: x(data.distances[$0]), y: y(data.requiredASL[$0])) }
            : []

        context.drawLayer { layer in
            layer.clip(to: plotPath)

            // Layer 1 — Twilight sky backdrop (vertical twilight + horizontal warming toward solar horizon on right)
            let verticalSky = Gradient(colors: scheme == .dark
                ? [Color(red: 0.06, green: 0.10, blue: 0.19),
                   Color(red: 0.12, green: 0.17, blue: 0.27),
                   Color(red: 0.22, green: 0.19, blue: 0.22)]
                : [Color(red: 0.80, green: 0.88, blue: 0.96),
                   Color(red: 0.91, green: 0.94, blue: 0.98),
                   Color(red: 0.98, green: 0.92, blue: 0.86)])
            layer.fill(
                plotPath,
                with: .linearGradient(verticalSky,
                                      startPoint: CGPoint(x: left, y: top),
                                      endPoint: CGPoint(x: left, y: bottom))
            )
            let horizonGlow = Gradient(colors: [
                Color.clear,
                Color(red: 0.98, green: 0.63, blue: 0.34).opacity(scheme == .dark ? 0.18 : 0.20)
            ])
            layer.fill(
                plotPath,
                with: .linearGradient(horizonGlow,
                                      startPoint: CGPoint(x: left + (right - left) * 0.38, y: top + (bottom - top) * 0.25),
                                      endPoint: CGPoint(x: right, y: bottom))
            )

            // Layer 2 — Earth Shadow (below requiredASL) & Sunlit Corridor (above requiredASL) + subtle rays
            if reqPoints.count > 1 {
                var shadowPath = Path()
                shadowPath.move(to: reqPoints[0])
                appendSmoothSegment(to: &shadowPath, points: reqPoints)
                shadowPath.addLine(to: CGPoint(x: right, y: bottom))
                shadowPath.addLine(to: CGPoint(x: left, y: bottom))
                shadowPath.closeSubpath()
                let shadowColor = scheme == .dark
                    ? Color(red: 0.03, green: 0.06, blue: 0.13).opacity(0.28)
                    : Color(red: 0.24, green: 0.32, blue: 0.45).opacity(0.12)
                layer.fill(shadowPath, with: .color(shadowColor))

                var sunlitPath = Path()
                sunlitPath.move(to: CGPoint(x: left, y: top))
                sunlitPath.addLine(to: CGPoint(x: right, y: top))
                sunlitPath.addLine(to: reqPoints[reqPoints.count - 1])
                appendSmoothSegment(to: &sunlitPath, points: reqPoints.reversed())
                sunlitPath.closeSubpath()

                let sunlitGrad = Gradient(colors: [
                    Color(red: 0.98, green: 0.68, blue: 0.30).opacity(0.02),
                    Color(red: 0.98, green: 0.60, blue: 0.24).opacity(scheme == .dark ? 0.16 : 0.15)
                ])
                layer.fill(
                    sunlitPath,
                    with: .linearGradient(sunlitGrad,
                                          startPoint: CGPoint(x: left, y: top),
                                          endPoint: CGPoint(x: right, y: bottom))
                )

                layer.drawLayer { rayLayer in
                    rayLayer.clip(to: sunlitPath)
                    let width = right - left
                    let height = bottom - top
                    for idx in 0..<4 {
                        let offset = Double(idx) * 0.19
                        let xTop = right - width * (0.04 + offset)
                        let rayW = width * 0.065
                        let slant = width * 0.34
                        var ray = Path()
                        ray.move(to: CGPoint(x: xTop, y: top - 4))
                        ray.addLine(to: CGPoint(x: xTop + rayW, y: top - 4))
                        ray.addLine(to: CGPoint(x: xTop + rayW - slant, y: bottom + 4))
                        ray.addLine(to: CGPoint(x: xTop - slant, y: bottom + 4))
                        ray.closeSubpath()
                        rayLayer.fill(
                            ray,
                            with: .linearGradient(
                                Gradient(colors: [
                                    Color(red: 1.0, green: 0.84, blue: 0.56).opacity(0.07),
                                    Color(red: 1.0, green: 0.72, blue: 0.38).opacity(0.0)
                                ]),
                                startPoint: CGPoint(x: right, y: top),
                                endPoint: CGPoint(x: left, y: top + height * 0.85)
                            )
                        )
                    }
                }
            }

            // Layer 3 — Altitude & dashed distance gridlines (+ optional Isobars)
            for km in stride(from: 0.0, through: 18_000.0, by: 3000.0) {
                let lineY = y(km)
                var grid = Path()
                grid.move(to: CGPoint(x: left, y: lineY))
                grid.addLine(to: CGPoint(x: right, y: lineY))
                layer.stroke(grid, with: .color(Color.secondary.opacity(km == 0 ? 0.08 : 0.15)), lineWidth: 0.6)
            }
            let distStep = maxDistance <= 120 ? 25.0 : maxDistance <= 250 ? 50.0 : 100.0
            for dist in stride(from: 0.0, through: maxDistance, by: distStep) where dist > 0 {
                let lineX = x(dist)
                var grid = Path()
                grid.move(to: CGPoint(x: lineX, y: top))
                grid.addLine(to: CGPoint(x: lineX, y: bottom))
                layer.stroke(grid, with: .color(Color.secondary.opacity(0.12)),
                             style: StrokeStyle(lineWidth: 0.6, dash: [3, 4]))
            }

            if showIsobars {
                for l in data.levels.indices {
                    var pts: [CGPoint] = []
                    var temps: [Double] = []
                    for i in data.distances.indices {
                        guard let h = scalar(data.heights, i, l) else { continue }
                        pts.append(CGPoint(x: x(data.distances[i]), y: y(h)))
                        if let temp = scalar(data.temps, i, l) { temps.append(temp) }
                    }
                    guard pts.count > 1 else { continue }
                    let isoPath = smoothOpenCurve(points: pts)
                    let avg = temps.isEmpty ? 0 : temps.reduce(0, +) / Double(temps.count)
                    let isoColor = avg < -30 ? Color(red: 0.48, green: 0.56, blue: 0.72)
                        : avg < 0 ? Color(red: 0.68, green: 0.50, blue: 0.46)
                        : Color(red: 0.80, green: 0.42, blue: 0.30)
                    layer.stroke(isoPath, with: .color(isoColor.opacity(0.35)), lineWidth: 1.0)
                }
            }

            // Layer 4 — Continuous organic cloud strata (low 3 -> mid 2 -> high 1)
            let sampleCount = Swift.max(1, data.distances.count - 1)
            let columnSpan = (right - left) / Double(sampleCount)

            for family in [3, 2, 1] {
                var runs: [[CloudRunPoint]] = []
                var currentRun: [CloudRunPoint] = []

                for i in data.distances.indices {
                    if let stratum = columnStratum(data: data, sample: i, family: family) {
                        let cx = x(data.distances[i])
                        let terrainY = data.terrain.indices.contains(i) ? y(data.terrain[i]) : bottom
                        var botY = Swift.min(terrainY - 1, y(stratum.baseASL))
                        var topY = Swift.max(top + 2, y(stratum.topASL))
                        if topY > botY - 2 {
                            let mid = Swift.min(Swift.max((topY + botY) * 0.5, top + 3), bottom - 3)
                            topY = mid - 1.5
                            botY = mid + 1.5
                        }
                        currentRun.append(CloudRunPoint(sampleIndex: i, cx: cx, topY: topY, bottomY: botY, stratum: stratum))
                    } else if !currentRun.isEmpty {
                        runs.append(currentRun)
                        currentRun = []
                    }
                }
                if !currentRun.isEmpty { runs.append(currentRun) }

                for run in runs {
                    let shape = cloudSilhouettePath(run: run, left: left, right: right, columnSpan: columnSpan)
                    let minTopY = run.map(\.topY).min() ?? top
                    let maxBotY = run.map(\.bottomY).max() ?? bottom
                    for (index, point) in run.enumerated() {
                        let alpha = point.stratum.coverage * 0.86
                        let densityLeft = index == 0 ? shape.leftX : (run[index - 1].cx + point.cx) * 0.5
                        let densityRight = index == run.count - 1 ? shape.rightX : (point.cx + run[index + 1].cx) * 0.5
                        layer.drawLayer { layer in
                            layer.clip(to: Path(CGRect(x: densityLeft, y: top, width: Swift.max(0, densityRight - densityLeft), height: bottom - top)))

                            let topColor: Color
                            let botColor: Color
                            switch family {
                            case 1:
                                topColor = (scheme == .dark ? Color(red: 0.78, green: 0.88, blue: 0.97) : Color(red: 0.92, green: 0.96, blue: 1.00)).opacity(alpha)
                                botColor = (scheme == .dark ? Color(red: 0.54, green: 0.70, blue: 0.87) : Color(red: 0.64, green: 0.78, blue: 0.92)).opacity(alpha * 0.92)
                            case 2:
                                topColor = (scheme == .dark ? Color(red: 0.56, green: 0.79, blue: 0.82) : Color(red: 0.68, green: 0.86, blue: 0.88)).opacity(alpha)
                                botColor = (scheme == .dark ? Color(red: 0.36, green: 0.60, blue: 0.65) : Color(red: 0.44, green: 0.67, blue: 0.72)).opacity(alpha * 0.94)
                            default:
                                topColor = (scheme == .dark ? Color(red: 0.50, green: 0.55, blue: 0.61) : Color(red: 0.62, green: 0.67, blue: 0.72)).opacity(alpha)
                                botColor = (scheme == .dark ? Color(red: 0.33, green: 0.38, blue: 0.44) : Color(red: 0.44, green: 0.49, blue: 0.54)).opacity(alpha * 0.96)
                            }

                            layer.fill(
                                shape.closed,
                                with: .linearGradient(Gradient(colors: [topColor, botColor]),
                                                      startPoint: CGPoint(x: shape.leftX, y: minTopY),
                                                      endPoint: CGPoint(x: shape.leftX, y: maxBotY))
                            )
                            layer.stroke(shape.topEdge,
                                         with: .color(Color.white.opacity((scheme == .dark ? 0.25 : 0.45) * point.stratum.coverage)),
                                         lineWidth: 1.0)

                        }
                    }

                    var hatchStart = 0
                    while hatchStart < run.count {
                        let attenuated = run[hatchStart].stratum.status == 3
                            && (run[hatchStart].stratum.pathTransmission ?? 1.0) < 0.995
                        let hatchCoverage = run[hatchStart].stratum.coverage
                        var hatchEnd = hatchStart
                        while hatchEnd + 1 < run.count {
                            let next = run[hatchEnd + 1].stratum.status == 3
                                && (run[hatchEnd + 1].stratum.pathTransmission ?? 1.0) < 0.995
                            guard next == attenuated,
                                  abs(run[hatchEnd + 1].stratum.coverage - hatchCoverage) < 0.01 else { break }
                            hatchEnd += 1
                        }
                        if attenuated {
                            let hatchLeft = hatchStart == 0 ? shape.leftX : (run[hatchStart - 1].cx + run[hatchStart].cx) * 0.5
                            let hatchRight = hatchEnd == run.count - 1 ? shape.rightX : (run[hatchEnd].cx + run[hatchEnd + 1].cx) * 0.5
                            var hatch = Path()
                            let hatchHeight = bottom - top
                            for startX in stride(from: hatchLeft - hatchHeight, through: hatchRight, by: 9) {
                                hatch.move(to: CGPoint(x: startX, y: bottom))
                                hatch.addLine(to: CGPoint(x: startX + hatchHeight, y: top))
                            }
                            layer.drawLayer { hatchLayer in
                                hatchLayer.opacity = hatchCoverage
                                hatchLayer.clip(to: shape.closed)
                                hatchLayer.clip(to: Path(CGRect(x: hatchLeft, y: top,
                                                              width: Swift.max(1, hatchRight - hatchLeft),
                                                              height: hatchHeight)))
                                hatchLayer.stroke(hatch,
                                                  with: .color(Color(red: 0.98, green: 0.79, blue: 0.52)
                                                    .opacity(scheme == .dark ? 0.34 : 0.42)),
                                                  lineWidth: 0.8)
                            }
                        }
                        hatchStart = hatchEnd + 1
                    }

                    // Glow is a sampled-path diagnostic, not a prediction of sky coverage.
                    var subStart = 0
                    while subStart < run.count {
                        let st = run[subStart].stratum.status
                        let strength = run[subStart].stratum.visualStrength
                        var subEnd = subStart
                        while subEnd + 1 < run.count && run[subEnd + 1].stratum.status == st
                            && abs(run[subEnd + 1].stratum.visualStrength - strength) < 0.01 {
                            subEnd += 1
                        }
                        if st == 3 || st == 2 {
                            let subLeft = subStart == 0 ? shape.leftX : (run[subStart - 1].cx + run[subStart].cx) * 0.5
                            let subRight = subEnd == run.count - 1 ? shape.rightX : (run[subEnd].cx + run[subEnd + 1].cx) * 0.5
                            let subRun = Array(run[subStart...subEnd])
                            let subMinTop = subRun.map(\.topY).min() ?? minTopY
                            let subMaxBot = subRun.map(\.bottomY).max() ?? maxBotY

                            var subBotPts: [CGPoint] = []
                            if subStart == 0 {
                                subBotPts.append(CGPoint(x: shape.leftX, y: (run[0].topY + run[0].bottomY) * 0.5))
                            } else {
                                subBotPts.append(CGPoint(x: subLeft, y: (run[subStart - 1].bottomY + run[subStart].bottomY) * 0.5))
                            }
                            for p in subRun { subBotPts.append(CGPoint(x: p.cx, y: p.bottomY)) }
                            if subEnd == run.count - 1 {
                                subBotPts.append(CGPoint(x: shape.rightX, y: (run[subEnd].topY + run[subEnd].bottomY) * 0.5))
                            } else {
                                subBotPts.append(CGPoint(x: subRight, y: (run[subEnd].bottomY + run[subEnd + 1].bottomY) * 0.5))
                            }
                            let subBotCurve = smoothOpenCurve(points: subBotPts)

                            layer.drawLayer { cloudLayer in
                                cloudLayer.clip(to: shape.closed)
                                let bandRect = CGRect(x: subLeft, y: top, width: Swift.max(1, subRight - subLeft), height: bottom - top)
                                if st == 3 {
                                    let fireGlow = Gradient(stops: [
                                        .init(color: Color.clear, location: 0.0),
                                        .init(color: Color(red: 1.0, green: 0.620, blue: 0.267).opacity(0.42 * strength), location: 0.55),
                                        .init(color: Color(red: 0.961, green: 0.365, blue: 0.157).opacity(0.86 * strength), location: 1.0)
                                    ])
                                    cloudLayer.fill(
                                        Path(bandRect),
                                        with: .linearGradient(fireGlow,
                                                              startPoint: CGPoint(x: bandRect.midX, y: subMinTop),
                                                              endPoint: CGPoint(x: bandRect.midX, y: subMaxBot))
                                    )
                                } else {
                                    cloudLayer.fill(
                                        Path(bandRect),
                                        with: .color(Color.secondary.opacity(0.08))
                                    )
                                }
                            }

                            if st == 3 {
                                layer.stroke(subBotCurve,
                                             with: .color(Color(red: 0.98, green: 0.45, blue: 0.18).opacity(0.30 * strength)),
                                             style: StrokeStyle(lineWidth: 5.0 * Swift.min(1.3, strokeScale), lineCap: .round, lineJoin: .round))
                                layer.stroke(subBotCurve,
                                             with: .color(Color(red: 1.0, green: 0.54, blue: 0.20).opacity(strength)),
                                             style: StrokeStyle(lineWidth: 2.2, lineCap: .round, lineJoin: .round))
                            } else {
                                layer.stroke(subBotCurve,
                                             with: .color(Color.secondary.opacity(0.55)),
                                             style: StrokeStyle(lineWidth: 1.2, lineCap: .round, dash: [4, 3]))
                            }
                        }
                        subStart = subEnd + 1
                    }
                }
            }

            // Layer 5 — Smooth requiredASL illumination threshold curve + inline pill
            if reqPoints.count > 1 {
                let reqCurve = smoothOpenCurve(points: reqPoints)
                layer.stroke(reqCurve,
                             with: .color(Color(red: 0.96, green: 0.66, blue: 0.24).opacity(0.20)),
                             lineWidth: 5.0)
                layer.stroke(reqCurve,
                             with: .color(Color(red: 0.92, green: 0.59, blue: 0.19)),
                             style: StrokeStyle(lineWidth: 1.8, lineCap: .round, dash: [7, 4]))

                let pillIdx = Swift.min(reqPoints.count - 1, Swift.max(0, Int(Double(reqPoints.count) * 0.72)))
                let anchorPt = reqPoints[pillIdx]
                let pillText = Text(L10n.text("受光高度线", "Sunlit Base"))
                    .font(.system(size: 8.5, weight: .semibold))
                    .foregroundStyle(Color(red: 0.96, green: 0.72, blue: 0.34))
                let pillResolved = layer.resolve(pillText)
                let pillTextSize = pillResolved.measure(in: size)
                let pillW = pillTextSize.width + 10
                let pillH = pillTextSize.height + 4
                let pillX = Swift.min(right - pillW - 6, Swift.max(left + 6, anchorPt.x - pillW * 0.5))
                let pillY = Swift.max(top + 6, Swift.min(bottom - pillH - 6, anchorPt.y - pillH - 6))
                let pillRect = CGRect(x: pillX, y: pillY, width: pillW, height: pillH)
                layer.fill(Path(roundedRect: pillRect, cornerRadius: pillH * 0.5),
                           with: .color((scheme == .dark ? Color.black : Color.white).opacity(0.55)))
                layer.stroke(Path(roundedRect: pillRect, cornerRadius: pillH * 0.5),
                             with: .color(Color(red: 0.92, green: 0.59, blue: 0.19).opacity(0.45)),
                             lineWidth: 0.7)
                layer.draw(pillResolved, at: CGPoint(x: pillRect.midX, y: pillRect.midY), anchor: .center)
            }

            // Layer 6 — Smooth mountain/terrain silhouette
            if data.terrain.count == data.distances.count {
                let terrainPts = data.distances.indices.map { CGPoint(x: x(data.distances[$0]), y: y(data.terrain[$0])) }
                var fillPath = Path()
                if let firstT = terrainPts.first {
                    fillPath.move(to: firstT)
                    appendSmoothSegment(to: &fillPath, points: terrainPts)
                    fillPath.addLine(to: CGPoint(x: right, y: bottom))
                    fillPath.addLine(to: CGPoint(x: left, y: bottom))
                    fillPath.closeSubpath()
                }
                let terrainMinY = terrainPts.map(\.y).min() ?? CGFloat(bottom)
                let terrainGrad = Gradient(colors: scheme == .dark
                    ? [Color(red: 0.34, green: 0.40, blue: 0.42).opacity(0.76),
                       Color(red: 0.15, green: 0.18, blue: 0.22).opacity(0.92)]
                    : [Color(red: 0.44, green: 0.49, blue: 0.46).opacity(0.48),
                       Color(red: 0.28, green: 0.33, blue: 0.32).opacity(0.68)])
                layer.fill(fillPath,
                           with: .linearGradient(terrainGrad,
                                                 startPoint: CGPoint(x: left, y: terrainMinY),
                                                 endPoint: CGPoint(x: left, y: bottom)))
                let ridgeCurve = smoothOpenCurve(points: terrainPts)
                layer.stroke(ridgeCurve,
                             with: .color(Color(red: 0.45, green: 0.51, blue: 0.49)),
                             lineWidth: 1.6)
            }

            // Layer 7 — Observer beacon, right-edge sun cue, & observer sightline to primary burnable target
            let observerY = data.terrain.isEmpty ? bottom : y(data.terrain[0])
            let observer = CGPoint(x: x(0), y: Swift.min(bottom - 5, Swift.max(top + 10, observerY)))

            if let targetFocus = primaryBurnableFocus(data: data) {
                let targetPt = CGPoint(x: x(targetFocus.distanceKM), y: y(targetFocus.baseASL))
                var sightline = Path()
                sightline.move(to: observer)
                sightline.addLine(to: targetPt)
                layer.stroke(sightline,
                             with: .color(Color(red: 0.99, green: 0.62, blue: 0.28).opacity(0.62)),
                             style: StrokeStyle(lineWidth: 1.3, dash: [5, 4]))

                let ringOuter = CGRect(x: targetPt.x - 8, y: targetPt.y - 8, width: 16, height: 16)
                layer.fill(Path(ellipseIn: ringOuter), with: .color(Color(red: 0.98, green: 0.45, blue: 0.18).opacity(0.28)))
                let ringInner = CGRect(x: targetPt.x - 4.2, y: targetPt.y - 4.2, width: 8.4, height: 8.4)
                layer.fill(Path(ellipseIn: ringInner), with: .color(Color(red: 1.0, green: 0.56, blue: 0.22)))
                layer.stroke(Path(ellipseIn: ringInner), with: .color(.white.opacity(0.95)), lineWidth: 1.3)

                let baseKM = targetFocus.baseASL / 1000
                let targetText = Text(L10n.text(String(format: "受光候选 %.1fkm", baseKM),
                                                String(format: "Candidate %.1fkm", baseKM)))
                    .font(.system(size: 9, weight: .semibold))
                    .foregroundStyle(.white)
                let resolvedTarget = layer.resolve(targetText)
                let tSize = resolvedTarget.measure(in: size)
                let tW = tSize.width + 10
                let tH = tSize.height + 4
                let tX = Swift.min(right - tW - 6, Swift.max(left + 6, targetPt.x - tW * 0.5))
                let tY = targetPt.y - tH - 10 >= top + 6 ? targetPt.y - tH - 10 : Swift.min(bottom - tH - 6, targetPt.y + 10)
                let tRect = CGRect(x: tX, y: tY, width: tW, height: tH)
                layer.fill(Path(roundedRect: tRect, cornerRadius: tH * 0.5),
                           with: .color(Color(red: 0.92, green: 0.36, blue: 0.16).opacity(0.88)))
                layer.draw(resolvedTarget, at: CGPoint(x: tRect.midX, y: tRect.midY), anchor: .center)
            }

            let haloRect = CGRect(x: observer.x - 8, y: observer.y - 8, width: 16, height: 16)
            layer.fill(Path(ellipseIn: haloRect), with: .color(Color(red: 0.96, green: 0.48, blue: 0.24).opacity(0.28)))
            let dotRect = CGRect(x: observer.x - 4.5, y: observer.y - 4.5, width: 9, height: 9)
            layer.fill(Path(ellipseIn: dotRect), with: .color(Color(red: 0.96, green: 0.48, blue: 0.24)))
            layer.stroke(Path(ellipseIn: dotRect), with: .color(.white.opacity(0.92)), lineWidth: 1.4)
            layer.draw(
                Text(L10n.text("观测点", "Observer"))
                    .font(.system(size: labelSize, weight: .semibold))
                    .foregroundStyle(.primary),
                at: CGPoint(x: observer.x + 10, y: Swift.max(top + 10, observer.y - 9)),
                anchor: .leading
            )

            let sunCueText: String = {
                if let az = number(section["solar_azimuth_deg"]) {
                    return L10n.text(String(format: "☀ 太阳方向 %.0f°", az), String(format: "☀ Sun %.0f°", az))
                }
                return L10n.text("☀ 太阳方向", "☀ Sun")
            }()
            layer.draw(
                Text(sunCueText)
                    .font(.system(size: 9.5, weight: .semibold))
                    .foregroundStyle(Color(red: 0.98, green: 0.72, blue: 0.34)),
                at: CGPoint(x: right - 10, y: top + 12),
                anchor: .trailing
            )

        }

        // Crisp rounded plot border
        context.stroke(plotPath,
                       with: .color(Color.secondary.opacity(scheme == .dark ? 0.28 : 0.22)),
                       lineWidth: 0.9)

        // Outside axis labels: Altitude (left)
        for km in stride(from: 0.0, through: 18_000.0, by: 3000.0) {
            context.draw(
                Text("\(Int(km / 1000))km").font(.system(size: labelSize)).foregroundStyle(.secondary),
                at: CGPoint(x: left - 6, y: y(km)),
                anchor: .trailing
            )
        }

        // Outside axis labels: Distance (bottom, skip 0km)
        let distStep = maxDistance <= 120 ? 25.0 : maxDistance <= 250 ? 50.0 : 100.0
        for dist in stride(from: 0.0, through: maxDistance, by: distStep) where dist > 0 {
            let lx = x(dist)
            context.draw(
                Text("\(Int(dist))km").font(.system(size: labelSize)).foregroundStyle(.secondary),
                at: CGPoint(x: lx, y: bottom + 10),
                anchor: dist >= maxDistance - distStep * 0.25 ? .trailing : .center
            )
        }

        // Outside axis labels: Isobars (right)
        if showIsobars {
            var lastLabelY = -Double.infinity
            for l in data.levels.indices {
                let heightsForLevel = data.distances.indices.compactMap { scalar(data.heights, $0, l) }
                guard let lastH = heightsForLevel.last else { continue }
                let lineY = y(lastH)
                guard lineY >= top + 4, lineY <= bottom - 4, abs(lineY - lastLabelY) >= 15 else { continue }
                lastLabelY = lineY
                let label = Text("\(data.levels[l])hPa")
                    .font(.system(size: Swift.max(9.0, labelSize - 0.5), weight: .medium))
                    .foregroundStyle(scheme == .dark ? Color.primary.opacity(0.92) : Color.secondary)
                let resolved = context.resolve(label)
                let textSize = resolved.measure(in: size)
                let pillW = textSize.width + 8
                let pillH = textSize.height + 3
                let pillRect = CGRect(x: right + 3, y: lineY - pillH * 0.5, width: pillW, height: pillH)
                let pillPath = Path(roundedRect: pillRect, cornerRadius: pillH * 0.5)
                context.fill(pillPath,
                             with: .color((scheme == .dark ? Color(0x14, 0x1B, 0x2A) : Color.white).opacity(0.86)))
                context.stroke(pillPath,
                               with: .color(Color.secondary.opacity(scheme == .dark ? 0.36 : 0.24)),
                               lineWidth: 0.6)
                context.draw(resolved, at: CGPoint(x: pillRect.midX, y: pillRect.midY), anchor: .center)
            }
        }
    }

    private func primaryBurnableFocus(data: CrossSectionData) -> BurnableTargetFocus? {
        var litPoints: [(dist: Double, base: Double, amount: Double)] = []
        for i in data.distances.indices {
            for family in 1...3 {
                if let s = columnStratum(data: data, sample: i, family: family), s.glowStrength >= 0.5 {
                    litPoints.append((data.distances[i], s.baseASL, s.amount * s.glowStrength))
                }
            }
        }
        guard !litPoints.isEmpty else { return nil }
        let strongest = litPoints.max { $0.amount < $1.amount }!
        return BurnableTargetFocus(distanceKM: strongest.dist, baseASL: strongest.base)
    }

    private func offsetLabel(_ value: Any?) -> String {
        guard let value = value as? NSNumber, value.doubleValue.isFinite else { return "—" }
        let minutes = Int(value.doubleValue)
        return "\(minutes > 0 ? "+" : "")\(minutes) 分"
    }

    // MARK: legend & target diagnosis

    private var legend: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 12) {
                legendFireBase(L10n.text("受光候选（计路径衰减）", "Sunlit candidates (attenuated)"))
                legendCloudStrata(L10n.text("高/中/低云层", "High/Mid/Low clouds"))
                legendCorridor(L10n.text("受光区/地影区", "Sunlit / Shadow"))
                legendLine(L10n.text("受光高度线", "Sunlit threshold"),
                           scheme == .dark ? Color(red: 0.98, green: 0.72, blue: 0.32) : Color(red: 0.92, green: 0.59, blue: 0.19),
                           dashed: true)
                legendLine(L10n.text("几何/地形遮挡", "Geometric / terrain occlusion"),
                           Color.secondary,
                           dashed: true)
                legendTerrainSight(L10n.text("地形与视线", "Terrain & sightline"))
                legendPathTransmission(L10n.text("路径透射 T_c", "Path transmission T_c"))
            }
            .font(.system(size: 10))
            .foregroundStyle(scheme == .dark ? Color.primary.opacity(0.82) : Color.secondary)
            .padding(.vertical, 2)
        }
        .help(L10n.text("未着色不代表晴空；缺测层不绘制", "Unshaded does not imply clear sky; missing layers are omitted"))
    }

    private func legendFireBase(_ title: String) -> some View {
        HStack(spacing: 4) {
            RoundedRectangle(cornerRadius: 2)
                .fill(LinearGradient(colors: [Color(red: 0.72, green: 0.84, blue: 0.94),
                                              Color(red: 0.961, green: 0.365, blue: 0.157)],
                                     startPoint: .top, endPoint: .bottom))
                .frame(width: 13, height: 8)
                .overlay(alignment: .bottom) {
                    Rectangle().fill(Color(red: 1.0, green: 0.58, blue: 0.24)).frame(height: 2)
                }
                .overlay {
                    RoundedRectangle(cornerRadius: 2)
                        .stroke(Color.white.opacity(scheme == .dark ? 0.28 : 0.12), lineWidth: 0.6)
                }
            Text(title)
        }
    }

    private func legendCloudStrata(_ title: String) -> some View {
        let border = Color.white.opacity(scheme == .dark ? 0.32 : 0.15)
        return HStack(spacing: 3) {
            Capsule().fill(Color(red: 0.78, green: 0.89, blue: 0.99)).frame(width: 6, height: 7)
                .overlay { Capsule().stroke(border, lineWidth: 0.6) }
            Capsule().fill(Color(red: 0.56, green: 0.82, blue: 0.86)).frame(width: 6, height: 7)
                .overlay { Capsule().stroke(border, lineWidth: 0.6) }
            Capsule().fill(scheme == .dark ? Color(red: 0.58, green: 0.63, blue: 0.70) : Color(red: 0.46, green: 0.51, blue: 0.57))
                .frame(width: 6, height: 7)
                .overlay { Capsule().stroke(border, lineWidth: 0.6) }
            Text(title)
        }
    }

    private func legendCorridor(_ title: String) -> some View {
        HStack(spacing: 4) {
            RoundedRectangle(cornerRadius: 2)
                .fill(LinearGradient(colors: [Color(red: 0.98, green: 0.68, blue: 0.30).opacity(scheme == .dark ? 0.58 : 0.38),
                                              Color(red: 0.18, green: 0.26, blue: 0.42).opacity(scheme == .dark ? 0.78 : 0.48)],
                                     startPoint: .top, endPoint: .bottom))
                .frame(width: 13, height: 8)
                .overlay {
                    RoundedRectangle(cornerRadius: 2)
                        .stroke(Color.white.opacity(scheme == .dark ? 0.32 : 0.18), lineWidth: 0.6)
                }
            Text(title)
        }
    }

    private func legendTerrainSight(_ title: String) -> some View {
        HStack(spacing: 4) {
            ZStack(alignment: .bottomLeading) {
                Rectangle()
                    .fill(scheme == .dark ? Color(red: 0.56, green: 0.63, blue: 0.61) : Color(red: 0.41, green: 0.46, blue: 0.45).opacity(0.7))
                    .frame(width: 13, height: 4)
                Path { p in
                    p.move(to: CGPoint(x: 1, y: 6))
                    p.addLine(to: CGPoint(x: 12, y: 1))
                }
                .stroke(scheme == .dark ? Color(red: 1.0, green: 0.74, blue: 0.38) : Color(red: 0.99, green: 0.62, blue: 0.28),
                        style: StrokeStyle(lineWidth: 1.5, dash: [2.5, 2]))
            }
            .frame(width: 13, height: 8)
            Text(title)
        }
    }

    private func legendPathTransmission(_ title: String) -> some View {
        HStack(spacing: 4) {
            ZStack {
                RoundedRectangle(cornerRadius: 1.5)
                    .fill(Color(red: 0.42, green: 0.56, blue: 0.64).opacity(scheme == .dark ? 0.65 : 0.42))
                    .overlay {
                        RoundedRectangle(cornerRadius: 1.5)
                            .stroke(Color.white.opacity(scheme == .dark ? 0.26 : 0.12), lineWidth: 0.6)
                    }
                Path { path in
                    path.move(to: CGPoint(x: 1, y: 8))
                    path.addLine(to: CGPoint(x: 8, y: 1))
                    path.move(to: CGPoint(x: 7, y: 8))
                    path.addLine(to: CGPoint(x: 14, y: 1))
                }
                .stroke(Color(red: 1.0, green: 0.84, blue: 0.56), lineWidth: 1.0)
            }
            .frame(width: 15, height: 9)
            Text(title)
        }
    }

    private func legendLine(_ title: String, _ color: Color, dashed: Bool) -> some View {
        HStack(spacing: 4) {
            Rectangle().fill(Color.clear).frame(width: 14, height: 0)
                .overlay { Rectangle().stroke(color, style: StrokeStyle(lineWidth: 1.8, dash: dashed ? [3.5, 2.5] : [])) }
                .frame(height: 7)
            Text(title)
        }
    }

    /// Theoretical target status summary (Web target-strip parity).
    private func targetStrip(_ targets: [JSONObject]) -> some View {
        let burnable = targets.filter { $0["status"] as? String == "burnable" }
        return Group {
            if !targets.isEmpty {
                VStack(alignment: .leading, spacing: 4) {
                    Text(L10n.text("理论受光候选 · 返程云透过率来自采样剖面，非可烧云占比",
                                   "Theoretical candidates · sampled return-cloud transmission, not burnable sky coverage"))
                        .font(.system(size: 10, weight: .medium)).foregroundStyle(.primary)
                    if !burnable.isEmpty {
                        LazyVGrid(columns: [GridItem(.adaptive(minimum: 232), spacing: 6)], spacing: 6) {
                            ForEach(Array(burnable.prefix(8).enumerated()), id: \.offset) { _, target in
                                targetChip(target)
                            }
                        }
                    } else if let diagnostic = targets.first(where: { $0["status"] as? String != "burnable" }) {
                        Text("当前太阳方向没有受光云体候选：\(targetFamily(diagnostic))，\(diagnostic["status_reason"] as? String ?? "状态原因未提供")")
                            .font(.system(size: 9)).foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
            }
        }
    }

    private func targetChip(_ target: JSONObject) -> some View {
        let family = targetFamily(target)
        let phase = (target["cloud_phase"] as? JSONObject)?["label"] as? String ?? "unknown"
        let phaseText = phase == "ice" ? "冰相" : phase == "water" ? "水相" : phase == "mixed" ? "混合相" : "未知"
        let distance = number(target["distance_km"]).map { String(format: "%.0f", $0) } ?? "—"
        let base = number(target["cloud_base_asl_m"]).map { String(format: "%.1f", $0 / 1000) } ?? "—"
        let top = number(target["cloud_top_asl_m"]).map { String(format: "%.1f", $0 / 1000) } ?? "—"
        let returning = number(target["observer_cloud_transmission"]).map { String(format: "返程云透过 %.1f%%", $0 * 100) } ?? "返程云遮挡未评估"
        let text = "\(family) · \(phaseText) · \(distance) km · ASL \(base)–\(top) km · \(returning)"
        let accent: Color = (number(target["observer_cloud_transmission"]) ?? 0) >= 0.5
            ? Color(red: 0.94, green: 0.42, blue: 0.21) : .secondary
        return Text(text)
            .font(.system(size: 9)).monospacedDigit()
            .fixedSize(horizontal: false, vertical: true)
            .padding(.horizontal, 6).padding(.vertical, 3)
            .background(accent.opacity(0.08),
                        in: RoundedRectangle(cornerRadius: 4))
            .overlay { RoundedRectangle(cornerRadius: 4).stroke(accent.opacity(0.42), lineWidth: 1) }
            .help(target["status_reason"] as? String ?? text)
    }

    private func targetFamily(_ target: JSONObject) -> String {
        switch target["pressure_family"] as? String {
        case "high": return "高云压力族"
        case "middle": return "中云压力族"
        case "low": return "低云压力族"
        default: return target["pressure_family_label"] as? String ?? "云层"
        }
    }
}

/// Structured cloud-genus / cloud-phase diagnosis (plan item point-9). Reads the backend
/// proxy objects as-is; GFS point reports carry the fixed "not resolved" phase placeholder,
/// which is shown as 未解析 instead of a guessed phase (plan item point-15).
