import MapKit
import SwiftUI

/// 区域预测工作台（中国 / 东亚等区域 preset + MKMapView 区域热力图 + 城市排行 + 网格详情）。
struct RegionalWorkbenchView: View {
    @EnvironmentObject private var store: Store
    @Environment(\.colorScheme) private var scheme
    @Environment(\.horizontalSizeClass) private var sizeClass
    @Environment(\.dynamicTypeSize) private var typeSize

    private var model: RegionalModel { store.regionalForecast.model(store.regionalModel) }

    var body: some View {
        VStack(spacing: 14) {
            controlsCard
            WorkStaleResultBanner()
            heroSummaryCard
            heatmapCard
            if let coordinate = store.selectedRegionalCoordinate,
               let cell = model.cell(at: coordinate) ?? model.cityRanking.first(where: { $0.coordinate == coordinate }) {
                RegionalCellDetailCard(model: store.regionalModel, cell: cell)
            }
            rankingCard
        }
    }

    // MARK: - 控制面板

    private var controlsCard: some View {
        let dark = scheme == .dark
        return VStack(alignment: .leading, spacing: 11) {
            HStack {
                Text(L10n.text("区域预测参数", "Regional Parameters")).font(.headline)
                Spacer()
                Menu {
                    ForEach(store.availableRegions, id: \.code) { item in
                        Button {
                            store.selectRegionalPreset(item.code)
                        } label: {
                            HStack {
                                Text(item.label)
                                if store.selectedRegions.contains(item.code) {
                                    Image(systemName: "checkmark")
                                }
                            }
                        }
                    }
                } label: {
                    HStack(spacing: 5) {
                        Image(systemName: "map")
                        Text(store.regionalTitle)
                        Image(systemName: "chevron.down").font(.caption2)
                    }
                    .font(.caption.weight(.semibold))
                    .padding(.horizontal, 12)
                    .frame(minHeight: 44)
                    .background(FSDesign.surfaceFill(role: .grouped, dark: dark), in: Capsule())
                    .overlay {
                        Capsule().strokeBorder(FSDesign.surfaceBorder(role: .grouped, dark: dark, emphasized: false), lineWidth: 1)
                    }
                }
            }

            Text(L10n.t("目标日期")).font(.caption2).foregroundStyle(.secondary)
            WorkSegments(options: ["今天", "明天", "自定义"],
                         titles: [L10n.t("今天"), L10n.t("明天"), L10n.t("自定义")],
                         selection: Binding(get: { store.dateTab }, set: { store.chooseDate($0) }))
            if store.dateTab == "自定义" {
                WorkDateButton()
            }

            HStack(spacing: 10) {
                VStack(alignment: .leading, spacing: 5) {
                    Text(L10n.t("观测现象")).font(.caption2).foregroundStyle(.secondary)
                    WorkSegments(options: ["dawn", "dusk"],
                                 titles: [L10n.t("朝霞"), L10n.t("晚霞")],
                                 selection: $store.phenomenon, accented: true)
                }
                VStack(alignment: .leading, spacing: 5) {
                    Text(L10n.text("气象模式", "Model")).font(.caption2).foregroundStyle(.secondary)
                    WorkSegments(options: ["gfs", "ec"],
                                 titles: ["GFS", "EC"],
                                 selection: $store.regionalModel)
                }
            }

            let pageError = store.errorText(for: .point)
            if !pageError.isEmpty {
                HStack(alignment: .top, spacing: 8) {
                    Text(pageError).font(.caption).foregroundStyle(fsDanger).textSelection(.enabled)
                        .fixedSize(horizontal: false, vertical: true)
                    Spacer(minLength: 4)
                    Button { store.clearError() } label: {
                        Image(systemName: "xmark").font(.caption).foregroundStyle(.secondary)
                            .frame(minWidth: 44, minHeight: 44)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.borderless)
                    .accessibilityLabel(L10n.close)
                }
                .padding(10)
                .background(fsDanger.opacity(0.08), in: RoundedRectangle(cornerRadius: 8))
            }
        }
        .padding(15)
        .workSurface()
        .disabled(store.busy)
    }

    // MARK: - 区域 Hero 摘要

    private var heroSummaryCard: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                Circle().fill(modelColor(store.regionalModel)).frame(width: 7, height: 7)
                Text("\(store.regionalModel.uppercased()) · \(store.regionalTitle)")
                    .font(.caption.weight(.semibold))
                Spacer()
                Text(L10n.status(model.status))
                    .font(.caption2)
                    .foregroundStyle(model.error == nil ? Color.secondary : fsDanger)
            }

            HStack(alignment: .top, spacing: 14) {
                VStack(alignment: .leading, spacing: 4) {
                    HStack(alignment: .firstTextBaseline, spacing: 4) {
                        Text(model.peak?.quality.map { String(format: "%.2f", $0) } ?? "—")
                            .fireSkyFont(size: 30, weight: .semibold, relativeTo: .largeTitle)
                            .monospacedDigit()
                            .foregroundStyle(model.peak?.quality == nil ? Color.secondary : modelColor(store.regionalModel))
                        Text("/ 2.5").font(.caption2).foregroundStyle(.secondary)
                    }
                    Text(L10n.text("区域峰值", "Regional peak"))
                        .font(.caption2).foregroundStyle(.secondary)
                }

                Spacer(minLength: 8)

                VStack(alignment: .trailing, spacing: 4) {
                    if let peak = model.peak {
                        Text("\(L10n.text("最佳地点", "Best")) · \(peak.label)")
                            .font(.subheadline.weight(.semibold))
                            .lineLimit(1)
                    } else {
                        Text(L10n.text("等待区域数据", "Waiting for data"))
                            .font(.subheadline.weight(.medium))
                            .foregroundStyle(.secondary)
                    }
                    Text(model.available
                         ? L10n.text("\(model.validCount) 有效 · \(model.highCount) 高值 · \(model.missingCount) 缺测",
                                     "\(model.validCount) valid · \(model.highCount) high · \(model.missingCount) missing")
                         : L10n.text("高值格点 ≥ 1.50", "High quality ≥ 1.50"))
                        .font(.caption2).monospacedDigit().foregroundStyle(.secondary)
                }
            }

            if model.available {
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 6) { regionalMetaChips }
                    VStack(alignment: .leading, spacing: 6) { regionalMetaChips }
                }
                .font(.caption2).foregroundStyle(.secondary)
            }

            if let error = model.error {
                Text(error).font(.caption).foregroundStyle(fsDanger)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .workSurface(emphasized: model.available)
    }

    @ViewBuilder
    private var regionalMetaChips: some View {
        if let precision = model.precision {
            Text(precision).lineLimit(1).workChip()
        }
        if model.pointCount > 0 {
            Text(L10n.text("\(model.successCount)/\(model.pointCount) 点", "\(model.successCount)/\(model.pointCount) pts"))
                .lineLimit(1).monospacedDigit().workChip()
        }
        if let cycle = model.cycle {
            Text(cycle.prefix(16).replacingOccurrences(of: "T", with: " ") + "Z")
                .lineLimit(1).monospacedDigit().workChip()
        }
        if model.cacheStatus == "hit" {
            Text(L10n.text("缓存快照", "Cache hit")).lineLimit(1).workChip()
        }
    }

    // MARK: - Mercator Canvas 热力图

    private var heatmapCard: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text(L10n.text("区域分布热图", "Regional Heatmap")).font(.subheadline.weight(.semibold))
                Spacer()
                Text(L10n.text("点击格点查看详情", "Tap cell to inspect"))
                    .font(.caption2).foregroundStyle(.secondary)
            }

            if model.cells.isEmpty {
                RegionalMercatorHeatmap(
                    cells: [],
                    cities: [],
                    bounds: store.selectedRegionBounds,
                    selected: nil,
                    onTapCoordinate: { _, _ in }
                )
                .frame(height: sizeClass == .regular ? 320 : 230)
                .clipShape(RoundedRectangle(cornerRadius: 10))
                .overlay {
                    VStack(spacing: 8) {
                        Image(systemName: "map").font(.title2).foregroundStyle(.secondary)
                        Text(model.available
                             ? L10n.text("该区域暂无可绘制格点", "No grid cells available")
                             : L10n.text("运行区域预测后，这里将渲染 0.25° 墨卡托热力分布图。", "Run a regional forecast to render the Mercator heatmap."))
                            .font(.caption).foregroundStyle(.secondary).multilineTextAlignment(.center)
                    }
                    .padding(14)
                    .background(.ultraThinMaterial, in: RoundedRectangle(cornerRadius: 10))
                    .padding(.horizontal, 16)
                }
                .overlay {
                    RoundedRectangle(cornerRadius: 10)
                        .strokeBorder(Color.secondary.opacity(0.22), lineWidth: 1)
                }
            } else {
                RegionalMercatorHeatmap(
                    cells: model.cells,
                    cities: Array(model.cityRanking.prefix(15)),
                    bounds: store.selectedRegionBounds,
                    selected: store.selectedRegionalCoordinate
                ) { lat, lon in
                    if let hit = model.hit(lat: lat, lon: lon, maxDistanceDeg: max(1.5, model.pointSpacingDeg * 1.5)) {
                        store.selectedRegionalCoordinate = hit
                    } else if let nearestCity = model.cityRanking.min(by: {
                        hypot($0.coordinate.lat - lat, $0.coordinate.lon - lon) <
                        hypot($1.coordinate.lat - lat, $1.coordinate.lon - lon)
                    }), hypot(nearestCity.coordinate.lat - lat, nearestCity.coordinate.lon - lon) <= 3.0 {
                        store.selectedRegionalCoordinate = nearestCity.coordinate
                    }
                }
                .frame(height: sizeClass == .regular ? 340 : 250)
                .clipShape(RoundedRectangle(cornerRadius: 10))
                .overlay {
                    RoundedRectangle(cornerRadius: 10)
                        .strokeBorder(Color.secondary.opacity(0.22), lineWidth: 1)
                }

                heatmapLegend
            }
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .workSurface()
    }

    private var heatmapLegend: some View {
        HStack(spacing: 8) {
            Text(L10n.t("质量指数"))
            VStack(spacing: 2) {
                HStack(spacing: 0) {
                    ForEach(0..<RegionalPalette.steps, id: \.self) { index in
                        RegionalPalette.color(index)
                    }
                }
                .frame(width: 140, height: 7)
                .clipShape(Capsule())
                HStack(spacing: 0) {
                    Text("0")
                    Spacer(minLength: 0)
                    Text("0.5")
                    Spacer(minLength: 0)
                    Text("1.0")
                    Spacer(minLength: 0)
                    Text("1.5")
                    Spacer(minLength: 0)
                    Text("2.0")
                    Spacer(minLength: 0)
                    Text("2.5")
                }
                .frame(width: 140)
            }
            Spacer(minLength: 4)
            Rectangle()
                .stroke(.secondary.opacity(0.5), style: StrokeStyle(lineWidth: 1, dash: [2, 2]))
                .frame(width: 10, height: 10)
            Text(L10n.t("缺测"))
        }
        .font(.caption2)
        .foregroundStyle(.secondary)
    }

    // MARK: - 城市与高值排行

    private var rankingCard: some View {
        let query = store.regionalQuery.trimmingCharacters(in: .whitespacesAndNewlines)
        let isCities = store.regionalInspectorMode == "cities"
        let sourceRows = isCities ? model.cityRanking : model.ranked
        let filteredRows = Array((query.isEmpty ? sourceRows : sourceRows.filter {
            $0.label.localizedCaseInsensitiveContains(query)
        }).prefix(100))

        return VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text(isCities ? L10n.text("城市 Top 排行", "City Top Ranking") : L10n.text("高值格点排行", "Top Grid Cells"))
                    .font(.subheadline.weight(.semibold))
                Spacer()
                WorkSegments(
                    options: ["cities", "grid"],
                    titles: [L10n.text("城市", "Cities"), L10n.text("网格", "Grid")],
                    selection: $store.regionalInspectorMode
                )
                .frame(width: 132)
            }

            if !sourceRows.isEmpty {
                HStack(spacing: 7) {
                    Image(systemName: "magnifyingglass").font(.caption).foregroundStyle(.secondary)
                    TextField(isCities ? L10n.text("搜索城市", "Search city") : L10n.text("搜索格点", "Search cell"),
                              text: $store.regionalQuery)
                        .textFieldStyle(.plain)
                    if !store.regionalQuery.isEmpty {
                        Button { store.regionalQuery = "" } label: {
                            Image(systemName: "xmark.circle.fill").font(.caption).foregroundStyle(.secondary)
                                .frame(minWidth: 44, minHeight: 44)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .frame(width: 30, height: 28)
                        .accessibilityLabel(L10n.text("清除搜索", "Clear search"))
                    }
                }
                .padding(.horizontal, 10)
                .frame(minHeight: 44)
                .background(Color.secondary.opacity(0.08), in: RoundedRectangle(cornerRadius: 8))
            }

            if filteredRows.isEmpty {
                Text(isCities && model.cityRankingStatus == "unavailable"
                     ? (model.cityRankingReason ?? L10n.text("该区域暂无城市排行", "City ranking unavailable"))
                     : (model.available ? L10n.text("无匹配结果", "No matches") : L10n.text("等待区域预测结果", "Waiting for regional forecast")))
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .padding(.vertical, 20)
                    .frame(maxWidth: .infinity, alignment: .center)
            } else {
                LazyVStack(spacing: 0) {
                    ForEach(Array(filteredRows.enumerated()), id: \.element.id) { index, cell in
                        let isSelected = store.selectedRegionalCoordinate == cell.coordinate
                        Button {
                            store.selectedRegionalCoordinate = cell.coordinate
                        } label: {
                            HStack(spacing: 10) {
                                Text("\(index + 1)")
                                    .font(.caption.weight(.bold))
                                    .monospacedDigit()
                                    .foregroundStyle(index < 3 ? warm : Color.secondary)
                                    .frame(width: 24, alignment: .leading)
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(cell.label).font(.subheadline.weight(.medium)).foregroundStyle(.primary)
                                    HStack(spacing: 6) {
                                        Text(L10n.qualityLevel(cell.level))
                                        Text("·")
                                        Text(timeLabel(cell.bestTime))
                                    }
                                    .font(.caption2).foregroundStyle(.secondary)
                                }
                                Spacer(minLength: 4)
                                Text(cell.quality.map { String(format: "%.2f", $0) } ?? "—")
                                    .font(.headline.weight(.semibold))
                                    .monospacedDigit()
                                    .foregroundStyle(cell.quality.map { RegionalPalette.fill($0).swiftUIColor } ?? Color.secondary)
                            }
                            .padding(.horizontal, 10)
                            .padding(.vertical, 9)
                            .frame(minHeight: 44)
                            .background(isSelected ? coolAccent.opacity(0.12) : Color.clear, in: RoundedRectangle(cornerRadius: 8))
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        if index < filteredRows.count - 1 {
                            Divider().opacity(0.4)
                        }
                    }
                }
            }
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .workSurface()
    }
}

/// 基于 Apple Maps (MKMapView + 自定义 MKOverlay/MKOverlayRenderer) 的区域热力图。
private struct RegionalMercatorHeatmap: View {
    let cells: [RegionalCell]
    let cities: [RegionalCell]
    let bounds: [Double]?
    let selected: GridCoordinate?
    let onTapCoordinate: (Double, Double) -> Void
    @StateObject private var proxy = MapProxy()

    var body: some View {
        RegionalMKMapView(
            cells: cells,
            cities: cities,
            bounds: bounds,
            selected: selected,
            onTapCoordinate: onTapCoordinate,
            proxy: proxy
        )
        .overlay(alignment: .bottomTrailing) {
            VStack(spacing: 8) {
                Button {
                    fitRegion()
                } label: {
                    Image(systemName: "arrow.up.left.and.arrow.down.right")
                        .fireSkyFont(size: 13, weight: .semibold, relativeTo: .callout)
                        .frame(width: 44, height: 44)
                        .background(.regularMaterial, in: Circle())
                        .overlay { Circle().stroke(.secondary.opacity(0.3), lineWidth: 0.8) }
                        .contentShape(Circle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(L10n.text("重置区域视野", "Reset region view"))

                MapZoomControls(proxy: proxy)
            }
            .padding(10)
        }
    }

    private func fitRegion() {
        guard let map = proxy.map else { return }
        let region = RegionalHeatmapOverlay.region(cells: cells, bounds: bounds)
        map.setRegion(region, animated: true)
    }
}

private final class RegionalHeatmapOverlay: NSObject, MKOverlay {
    let cells: [RegionalCell]
    let stepLat: Double
    let stepLon: Double
    let boundingMapRect: MKMapRect
    let coordinate: CLLocationCoordinate2D

    init(cells: [RegionalCell], bounds: [Double]?) {
        self.cells = cells
        let (stepLat, stepLon) = Self.spacing(for: cells)
        self.stepLat = stepLat
        self.stepLon = stepLon

        let region = Self.region(cells: cells, bounds: bounds)
        self.coordinate = region.center

        let west = region.center.longitude - region.span.longitudeDelta * 0.5
        let east = region.center.longitude + region.span.longitudeDelta * 0.5
        let south = max(-85.0, region.center.latitude - region.span.latitudeDelta * 0.5)
        let north = min(85.0, region.center.latitude + region.span.latitudeDelta * 0.5)

        let topLeft = MKMapPoint(CLLocationCoordinate2D(latitude: north, longitude: west))
        let bottomRight = MKMapPoint(CLLocationCoordinate2D(latitude: south, longitude: east))
        let minX = min(topLeft.x, bottomRight.x)
        let minY = min(topLeft.y, bottomRight.y)
        let width = max(1000.0, abs(bottomRight.x - topLeft.x))
        let height = max(1000.0, abs(bottomRight.y - topLeft.y))
        self.boundingMapRect = MKMapRect(x: minX, y: minY, width: width, height: height)
        super.init()
    }

    static func spacing(for cells: [RegionalCell]) -> (lat: Double, lon: Double) {
        let lats = Array(Set(cells.map(\.coordinate.lat))).sorted()
        let lons = Array(Set(cells.map(\.coordinate.lon))).sorted()
        let dLon = zip(lons, lons.dropFirst()).map { $1 - $0 }.filter { $0 > 0.05 }.min() ?? 0.25
        let dLat = zip(lats, lats.dropFirst()).map { $1 - $0 }.filter { $0 > 0.05 }.min() ?? 0.25
        return (min(5.0, max(0.25, dLat)), min(5.0, max(0.25, dLon)))
    }

    static func region(cells: [RegionalCell], bounds: [Double]?) -> MKCoordinateRegion {
        let lats = cells.map(\.coordinate.lat)
        let lons = cells.map(\.coordinate.lon)
        let west = bounds?[0] ?? lons.min() ?? 73.0
        let south = bounds?[1] ?? lats.min() ?? 18.0
        let east = bounds?[2] ?? lons.max() ?? 136.0
        let north = bounds?[3] ?? lats.max() ?? 54.0

        let (stepLat, stepLon) = spacing(for: cells)
        let latSpan = min(140.0, max(2.0, (north - south) + stepLat))
        let lonSpan = min(350.0, max(2.0, (east >= west ? east - west : east + 360 - west) + stepLon))
        let centerLat = min(80.0, max(-80.0, (south + north) * 0.5))
        let centerLon: Double = east >= west
            ? (west + east) * 0.5
            : (((west + (east + 360.0)) * 0.5 + 180.0).truncatingRemainder(dividingBy: 360.0) - 180.0)

        return MKCoordinateRegion(
            center: CLLocationCoordinate2D(latitude: centerLat, longitude: centerLon),
            span: MKCoordinateSpan(latitudeDelta: latSpan, longitudeDelta: lonSpan)
        )
    }
}

private final class RegionalHeatmapOverlayRenderer: MKOverlayRenderer {
    override func draw(_ mapRect: MKMapRect, zoomScale: MKZoomScale, in context: CGContext) {
        guard let heatmap = overlay as? RegionalHeatmapOverlay else { return }
        let halfLat = heatmap.stepLat * 0.5
        let halfLon = heatmap.stepLon * 0.5
        let seamOverlap = 0.6 / max(zoomScale, 0.0001)

        for cell in heatmap.cells {
            let minLat = max(-85.0, cell.coordinate.lat - halfLat)
            let maxLat = min(85.0, cell.coordinate.lat + halfLat)
            let minLon = max(-180.0, cell.coordinate.lon - halfLon)
            let maxLon = min(180.0, cell.coordinate.lon + halfLon)
            guard maxLat > minLat, maxLon > minLon else { continue }

            let tl = MKMapPoint(CLLocationCoordinate2D(latitude: maxLat, longitude: minLon))
            let br = MKMapPoint(CLLocationCoordinate2D(latitude: minLat, longitude: maxLon))
            let cellMapRect = MKMapRect(
                x: min(tl.x, br.x),
                y: min(tl.y, br.y),
                width: abs(br.x - tl.x),
                height: abs(br.y - tl.y)
            )
            guard cellMapRect.intersects(mapRect) else { continue }

            let cgRect = rect(for: cellMapRect)
            if let quality = cell.quality {
                let fill = RegionalPalette.fill(quality)
                let alpha = min(0.84, max(0.24, CGFloat(fill.alpha) / 255.0 * 0.82))
                context.setFillColor(fill.uiColor.withAlphaComponent(alpha).cgColor)
                context.fill(cgRect.insetBy(dx: -seamOverlap, dy: -seamOverlap))
            } else {
                context.setStrokeColor(UIColor.secondaryLabel.withAlphaComponent(0.32).cgColor)
                context.setLineWidth(max(0.75 / max(zoomScale, 0.0001), 0.5))
                let dash = 3.0 / max(zoomScale, 0.0001)
                context.setLineDash(phase: 0, lengths: [dash, dash])
                context.stroke(cgRect)
            }
        }
    }
}

private final class RegionalCityAnnotation: NSObject, MKAnnotation {
    let coordinate: CLLocationCoordinate2D
    let title: String?

    init(cell: RegionalCell) {
        self.coordinate = CLLocationCoordinate2D(latitude: cell.coordinate.lat, longitude: cell.coordinate.lon)
        self.title = cell.label
        super.init()
    }
}

private final class RegionalSelectedAnnotation: NSObject, MKAnnotation {
    let coordinate: CLLocationCoordinate2D

    init(selected: GridCoordinate) {
        self.coordinate = CLLocationCoordinate2D(latitude: selected.lat, longitude: selected.lon)
        super.init()
    }
}

private struct RegionalMKMapView: UIViewRepresentable {
    let cells: [RegionalCell]
    let cities: [RegionalCell]
    let bounds: [Double]?
    let selected: GridCoordinate?
    let onTapCoordinate: (Double, Double) -> Void
    let proxy: MapProxy

    func makeCoordinator() -> Coordinator {
        Coordinator(onTapCoordinate: onTapCoordinate)
    }

    func makeUIView(context: Context) -> EmbeddedMKMapView {
        let map = EmbeddedMKMapView(frame: .zero)
        map.delegate = context.coordinator
        map.isZoomEnabled = true
        map.isScrollEnabled = true
        map.isRotateEnabled = false
        map.isPitchEnabled = false
        map.showsCompass = false
        map.showsScale = true
        map.pointOfInterestFilter = .excludingAll

        let config = MKStandardMapConfiguration(elevationStyle: .flat, emphasisStyle: .muted)
        config.pointOfInterestFilter = .excludingAll
        map.preferredConfiguration = config

        let region = RegionalHeatmapOverlay.region(cells: cells, bounds: bounds)
        map.setRegion(region, animated: false)

        let tap = UITapGestureRecognizer(target: context.coordinator, action: #selector(Coordinator.handleTap(_:)))
        map.addGestureRecognizer(tap)

        proxy.map = map
        return map
    }

    func updateUIView(_ map: EmbeddedMKMapView, context: Context) {
        let coordinator = context.coordinator
        coordinator.onTapCoordinate = onTapCoordinate

        let boundsKey = bounds?.map { String(format: "%.2f", $0) }.joined(separator: ",") ?? "auto"
        var hasher = Hasher()
        hasher.combine(boundsKey)
        hasher.combine(cells.count)
        hasher.combine(cities.count)
        for cell in cells {
            hasher.combine(cell.coordinate.lat.bitPattern)
            hasher.combine(cell.coordinate.lon.bitPattern)
            hasher.combine(cell.quality?.bitPattern)
        }
        for city in cities {
            hasher.combine(city.name)
            hasher.combine(city.coordinate.lat.bitPattern)
            hasher.combine(city.coordinate.lon.bitPattern)
            hasher.combine(city.quality?.bitPattern)
        }
        let dataSignature = "\(boundsKey)|\(cells.count)|\(cities.count)|\(hasher.finalize())"

        if dataSignature != coordinator.dataSignature {
            let boundsChanged = boundsKey != coordinator.boundsKey || (coordinator.hadCells != !cells.isEmpty)
            coordinator.dataSignature = dataSignature
            coordinator.boundsKey = boundsKey
            coordinator.hadCells = !cells.isEmpty

            map.removeOverlays(map.overlays)
            if !cells.isEmpty {
                let overlay = RegionalHeatmapOverlay(cells: cells, bounds: bounds)
                map.addOverlay(overlay, level: .aboveLabels)
            }

            let cityAnnotations = map.annotations.filter { $0 is RegionalCityAnnotation }
            map.removeAnnotations(cityAnnotations)
            map.addAnnotations(cities.map(RegionalCityAnnotation.init))

            if boundsChanged {
                let region = RegionalHeatmapOverlay.region(cells: cells, bounds: bounds)
                map.setRegion(region, animated: false)
            }
        }

        let selectedKey = selected.map { "\($0.lat)-\($0.lon)" } ?? ""
        if selectedKey != coordinator.selectedSignature {
            coordinator.selectedSignature = selectedKey
            let existing = map.annotations.filter { $0 is RegionalSelectedAnnotation }
            map.removeAnnotations(existing)
            if let selected {
                map.addAnnotation(RegionalSelectedAnnotation(selected: selected))
            }
        }
    }

    @MainActor final class Coordinator: NSObject, MKMapViewDelegate {
        var onTapCoordinate: (Double, Double) -> Void
        var dataSignature = ""
        var boundsKey = ""
        var hadCells = false
        var selectedSignature = ""

        init(onTapCoordinate: @escaping (Double, Double) -> Void) {
            self.onTapCoordinate = onTapCoordinate
        }

        @objc func handleTap(_ gesture: UITapGestureRecognizer) {
            guard let map = gesture.view as? MKMapView else { return }
            let pt = gesture.location(in: map)
            let coord = map.convert(pt, toCoordinateFrom: map)
            onTapCoordinate(coord.latitude, coord.longitude)
        }

        func mapView(_ mapView: MKMapView, rendererFor overlay: MKOverlay) -> MKOverlayRenderer {
            if overlay is RegionalHeatmapOverlay {
                return RegionalHeatmapOverlayRenderer(overlay: overlay)
            }
            return MKOverlayRenderer(overlay: overlay)
        }

        func mapView(_ mapView: MKMapView, viewFor annotation: MKAnnotation) -> MKAnnotationView? {
            if annotation is RegionalSelectedAnnotation {
                let id = "regional-selected-ring"
                let view = mapView.dequeueReusableAnnotationView(withIdentifier: id)
                    ?? MKAnnotationView(annotation: annotation, reuseIdentifier: id)
                view.annotation = annotation
                view.canShowCallout = false
                view.isUserInteractionEnabled = false
                view.displayPriority = .required
                view.frame = CGRect(x: 0, y: 0, width: 18, height: 18)
                view.layer.sublayers?.forEach { $0.removeFromSuperlayer() }

                let outer = CAShapeLayer()
                outer.path = UIBezierPath(ovalIn: CGRect(x: 1, y: 1, width: 16, height: 16)).cgPath
                outer.fillColor = UIColor.clear.cgColor
                outer.strokeColor = UIColor(red: 210 / 255.0, green: 90 / 255.0, blue: 54 / 255.0, alpha: 1).cgColor
                outer.lineWidth = 2.5

                let inner = CAShapeLayer()
                inner.path = UIBezierPath(ovalIn: CGRect(x: 3, y: 3, width: 12, height: 12)).cgPath
                inner.fillColor = UIColor.clear.cgColor
                inner.strokeColor = UIColor.white.cgColor
                inner.lineWidth = 2.0

                view.layer.addSublayer(outer)
                view.layer.addSublayer(inner)
                return view
            }

            if annotation is RegionalCityAnnotation {
                let id = "regional-city-dot"
                let view = mapView.dequeueReusableAnnotationView(withIdentifier: id)
                    ?? MKAnnotationView(annotation: annotation, reuseIdentifier: id)
                view.annotation = annotation
                view.canShowCallout = false
                view.isUserInteractionEnabled = false
                view.displayPriority = .defaultLow
                view.frame = CGRect(x: 0, y: 0, width: 8, height: 8)
                view.layer.cornerRadius = 4
                view.layer.backgroundColor = UIColor.white.withAlphaComponent(0.92).cgColor
                view.layer.borderWidth = 1.0
                view.layer.borderColor = UIColor.black.withAlphaComponent(0.55).cgColor
                return view
            }

            return nil
        }
    }
}

/// 选中网格/城市详情卡。
private struct RegionalCellDetailCard: View {
    @EnvironmentObject private var store: Store
    let model: String
    let cell: RegionalCell

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 8) {
                Text(cell.label).font(.subheadline.weight(.semibold))
                if let peakLevel = cell.peakLevel, !peakLevel.isEmpty {
                    Text(L10n.qualityLevel(peakLevel))
                        .font(.caption2.weight(.medium))
                        .padding(.horizontal, 8)
                        .padding(.vertical, 3)
                        .background(warm.opacity(0.14), in: Capsule())
                }
                Spacer()
                Button { store.selectedRegionalCoordinate = nil } label: {
                    Image(systemName: "xmark").font(.caption).foregroundStyle(.secondary)
                        .frame(minWidth: 44, minHeight: 44)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(L10n.close)
            }

            HStack(spacing: 10) {
                scoreBox(L10n.text("峰值质量 / 2.5", "Peak / 2.5"), cell.peakQuality)
                scoreBox(L10n.text("窗口质量 / 2.5", "Window / 2.5"), cell.eventQuality)
            }

            VStack(spacing: 4) {
                detailRow(L10n.t("坐标"), cell.coordinate.label)
                detailRow(L10n.t("主导压力族"), cell.pressureFamily.map { familyLabel($0) } ?? L10n.text("未提供", "N/A"))
                detailRow(L10n.t("有效可烧云量"), cell.cloudCoverageEffective.map { String(format: "%.1f%%", $0 * 100) } ?? L10n.text("未计算", "N/A"))
                detailRow(L10n.t("持续时长"), cell.durationMinutes.map {
                    L10n.text(String(format: "%.0f 分钟", $0), String(format: "%.0f min", $0))
                } ?? L10n.text("未计算", "N/A"))
                detailRow("AOD 550", cell.qualityAod.map { String(format: "%.3f", $0) } ?? L10n.text("未计算", "N/A"))
                detailRow(L10n.t("最佳时刻"), cell.bestTime.map { timeLabel($0) } ?? L10n.text("无明显峰值", "N/A"))
                detailRow(L10n.text("置信度", "Confidence"), cell.confidenceScore.map { "\(Int(($0 * 100).rounded()))%" } ?? L10n.text("未提供", "N/A"))
            }

            Button {
                store.openRegionalCellInPointForecast(cell, model: model)
            } label: {
                Label(L10n.text("在单点模式打开", "Open in Point Forecast"), systemImage: "arrow.up.forward.app")
                    .font(.caption.weight(.semibold))
                    .frame(maxWidth: .infinity, minHeight: 44)
            }
            .buttonStyle(.bordered)
            .tint(warm)
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .workSurface(emphasized: true)
    }

    private func scoreBox(_ title: String, _ value: Double?) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(title).font(.caption2).foregroundStyle(.secondary)
            Text(value.map { String(format: "%.3f", $0) } ?? L10n.text("未计算", "N/A"))
                .font(.title3.weight(.semibold))
                .monospacedDigit()
                .foregroundStyle(value == nil ? Color.secondary : Color.primary)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(10)
        .background(Color.primary.opacity(0.045), in: RoundedRectangle(cornerRadius: 8))
    }

    private func detailRow(_ title: String, _ value: String) -> some View {
        HStack {
            Text(title).foregroundStyle(.secondary)
            Spacer()
            Text(value).monospacedDigit()
        }
        .font(.caption)
    }
}
