import MapKit
import SwiftUI

/// 防止内嵌在 ScrollView 中的 MKMapView 拖拽时触发外层 ScrollView 纵向滚动冲突。
final class EmbeddedMKMapView: MKMapView, UIGestureRecognizerDelegate {
    private var attachedPanBlocker = false
    private weak var hookedScrollView: UIScrollView?

    override func didMoveToWindow() {
        super.didMoveToWindow()
        guard window != nil else { return }
        attachScrollConflictGuardIfNeeded()
    }

    private func attachScrollConflictGuardIfNeeded() {
        var ancestor = superview
        var enclosingScroll: UIScrollView?
        while let current = ancestor {
            if let scroll = current as? UIScrollView, !(current is MKMapView) {
                enclosingScroll = scroll
                break
            }
            ancestor = current.superview
        }
        guard let enclosingScroll, enclosingScroll !== hookedScrollView else { return }
        hookedScrollView = enclosingScroll

        if !attachedPanBlocker {
            let blockerPan = UIPanGestureRecognizer(target: self, action: #selector(handleMapPan(_:)))
            blockerPan.cancelsTouchesInView = false
            blockerPan.delaysTouchesBegan = false
            blockerPan.delaysTouchesEnded = false
            blockerPan.delegate = self
            addGestureRecognizer(blockerPan)
            attachedPanBlocker = true
        }

        for recognizer in gestureRecognizers ?? [] where recognizer is UIPanGestureRecognizer {
            enclosingScroll.panGestureRecognizer.require(toFail: recognizer)
        }
    }

    @objc private func handleMapPan(_ gesture: UIPanGestureRecognizer) {}

    func gestureRecognizer(
        _ gestureRecognizer: UIGestureRecognizer,
        shouldRecognizeSimultaneouslyWith otherGestureRecognizer: UIGestureRecognizer
    ) -> Bool {
        if let hookedScrollView, otherGestureRecognizer === hookedScrollView.panGestureRecognizer {
            return false
        }
        return true
    }
}

/// ForecastMap：单点地图选点（NSViewRepresentable → UIViewRepresentable）。
/// 区域绘制/网格 overlay 属区域预测，v1 不迁；滚轮缩放（桌面）降级为
/// 双指捏合（MKMapView 原生）+ 锚点缩放按钮（MapZoom.rect 承担同一几何语义）。
struct ForecastMap: View {
    @ObservedObject var store: Store
    var mini = false
    @StateObject private var proxy = MapProxy()

    var body: some View {
        InnerForecastMap(store: store, mini: mini, proxy: proxy)
            .overlay(alignment: .bottomTrailing) {
                MapZoomControls(proxy: proxy).padding(10)
            }
    }
}

private struct InnerForecastMap: UIViewRepresentable {
    @ObservedObject var store: Store
    var mini: Bool
    let proxy: MapProxy

    func makeCoordinator() -> Coordinator { Coordinator(store) }

    func makeUIView(context: Context) -> EmbeddedMKMapView {
        let map = EmbeddedMKMapView(frame: .zero)
        map.isZoomEnabled = true
        map.isScrollEnabled = true
        map.isRotateEnabled = false
        map.isPitchEnabled = false
        map.showsCompass = !mini
        map.showsScale = !mini
        map.pointOfInterestFilter = .excludingAll
        let configuration = MKStandardMapConfiguration(elevationStyle: .flat, emphasisStyle: .muted)
        configuration.pointOfInterestFilter = .excludingAll
        map.preferredConfiguration = configuration
        let safeLat = store.lat.isFinite ? min(max(store.lat, -90), 90) : 0
        let safeLon = store.lon.isFinite ? min(max(store.lon, -180), 180) : 0
        map.setRegion(MKCoordinateRegion(
            center: CLLocationCoordinate2D(latitude: safeLat, longitude: safeLon),
            span: MKCoordinateSpan(latitudeDelta: mini ? 0.025 : 3, longitudeDelta: mini ? 0.035 : 4)
        ), animated: false)
        let tap = UITapGestureRecognizer(target: context.coordinator,
                                         action: #selector(Coordinator.tap(_:)))
        map.addGestureRecognizer(tap)
        proxy.map = map
        return map
    }

    func updateUIView(_ map: EmbeddedMKMapView, context: Context) {
        guard store.lat.isFinite, store.lon.isFinite,
              (-90.0...90.0).contains(store.lat),
              (-180.0...180.0).contains(store.lon) else { return }
        let point = CLLocationCoordinate2D(latitude: store.lat, longitude: store.lon)
        guard CLLocationCoordinate2DIsValid(point) else { return }
        let coordinator = context.coordinator
        let signature = "\(store.lat)-\(store.lon)-\(store.name)"
        guard signature != coordinator.signature else { return }
        coordinator.signature = signature
        map.removeAnnotations(map.annotations)
        let pin = MKPointAnnotation()
        pin.coordinate = point
        pin.title = store.name
        map.addAnnotation(pin)
        if coordinator.lastLat != store.lat || coordinator.lastLon != store.lon {
            map.setCenter(point, animated: true)
            coordinator.lastLat = store.lat
            coordinator.lastLon = store.lon
        }
    }

    @MainActor final class Coordinator: NSObject {
        let store: Store
        var signature = ""
        var lastLat = Double.nan
        var lastLon = Double.nan
        init(_ store: Store) { self.store = store }

        @objc func tap(_ gesture: UITapGestureRecognizer) {
            guard let map = gesture.view as? MKMapView, !store.busy else { return }
            let coordinate = map.convert(gesture.location(in: map), toCoordinateFrom: map)
            store.selectPoint(lat: coordinate.latitude, lon: coordinate.longitude)
        }
    }
}

/// 桌面 WheelZoomMapView 锚点缩放的移动替代：以 MapZoom.rect（原样迁移）为
/// 几何核心的 +/- 按钮；捏合手势仍交给 MKMapView 原生处理。
final class MapProxy: ObservableObject {
    weak var map: MKMapView?

    func zoom(_ delta: Double) {
        guard let map else { return }
        let current = map.visibleMapRect
        let anchor = MKMapPoint(map.centerCoordinate)
        guard let rect = MapZoom.rect(
            CGRect(x: current.origin.x, y: current.origin.y, width: current.width, height: current.height),
            anchor: CGPoint(x: anchor.x, y: anchor.y),
            delta: delta, precise: false, worldSize: MKMapRect.world.width
        ) else { return }
        map.setVisibleMapRect(MKMapRect(x: rect.minX, y: rect.minY, width: rect.width, height: rect.height), animated: false)
    }
}

struct MapZoomControls: View {
    let proxy: MapProxy
    var body: some View {
        VStack(spacing: 8) {
            zoomButton("plus", delta: 1, accessibility: L10n.text("放大地图", "Zoom in"))
            zoomButton("minus", delta: -1, accessibility: L10n.text("缩小地图", "Zoom out"))
        }
    }

    private func zoomButton(_ symbol: String, delta: Double, accessibility: String) -> some View {
        Button { proxy.zoom(delta) } label: {
            Image(systemName: symbol)
                .fireSkyFont(size: 14, weight: .semibold, relativeTo: .callout)
                .frame(width: 44, height: 44)
                .background(.regularMaterial, in: Circle())
                .overlay { Circle().stroke(.secondary.opacity(0.3), lineWidth: 0.8) }
                .contentShape(Circle())
        }.buttonStyle(.plain)
            .accessibilityLabel(accessibility)
    }
}

/// 「大地图」选点弹层（浮动坐标/地名/海拔徽标 + GPS 定位 + 收藏星标）。
struct MapPickerSheet: View {
    @EnvironmentObject private var store: Store

    private var matchingFavorite: JSONObject? {
        store.favorites.first { item in
            guard let favLat = (item["lat"] as? NSNumber)?.doubleValue,
                  let favLon = (item["lon"] as? NSNumber)?.doubleValue else { return false }
            return abs(favLat - store.lat) < 0.0005 && abs(favLon - store.lon) < 0.0005
        }
    }

    private var isFavorited: Bool { matchingFavorite != nil }

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Text(L10n.text("地图选点", "Choose on Map")).font(.headline)
                Spacer()
                Button(L10n.text("完成", "Done")) { store.showMapPicker = false }
                    .font(.body.weight(.semibold))
                    .frame(minWidth: 44, minHeight: 44)
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 8)

            ForecastMap(store: store)
                .overlay(alignment: .top) {
                    floatingBadge
                        .padding(.horizontal, 12)
                        .padding(.top, 12)
                }
                .overlay(alignment: .bottomLeading) {
                    HStack(spacing: 10) {
                        Button {
                            store.locate()
                        } label: {
                            Group {
                                if store.locating {
                                    ProgressView().controlSize(.small)
                                } else {
                                    Image(systemName: "location.fill")
                                        .fireSkyFont(size: 16, weight: .semibold, relativeTo: .body)
                                }
                            }
                            .frame(width: 44, height: 44)
                            .background(.regularMaterial, in: Circle())
                            .overlay { Circle().stroke(.secondary.opacity(0.3), lineWidth: 0.8) }
                            .contentShape(Circle())
                        }
                        .buttonStyle(.plain)
                        .disabled(store.locating || store.busy)
                        .accessibilityLabel(L10n.text("获取当前位置", "Use current location"))

                        Button {
                            if let existing = matchingFavorite {
                                store.removeFavorite(existing)
                            } else {
                                store.starLocation()
                            }
                        } label: {
                            Image(systemName: isFavorited ? "star.fill" : "star")
                                .fireSkyFont(size: 16, weight: .semibold, relativeTo: .body)
                                .foregroundStyle(isFavorited ? warm : Color.primary)
                                .frame(width: 44, height: 44)
                                .background(.regularMaterial, in: Circle())
                                .overlay { Circle().stroke(.secondary.opacity(0.3), lineWidth: 0.8) }
                                .contentShape(Circle())
                        }
                        .buttonStyle(.plain)
                        .disabled(!store.metadataReady && !isFavorited)
                        .accessibilityLabel(isFavorited
                                            ? L10n.text("取消收藏当前点", "Remove from favorites")
                                            : L10n.t("收藏当前点"))
                    }
                    .padding(12)
                }
        }
    }

    private var floatingBadge: some View {
        HStack(spacing: 10) {
            Circle()
                .fill(store.metadataReady ? warm : fsWarning)
                .frame(width: 8, height: 8)
            VStack(alignment: .leading, spacing: 2) {
                Text(store.name)
                    .font(.subheadline.weight(.semibold))
                    .lineLimit(1)
                Text(formatLatLon(store.lat, store.lon))
                    .font(.caption.monospacedDigit())
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }
            Spacer(minLength: 6)
            VStack(alignment: .trailing, spacing: 2) {
                Text(store.metadataReady
                     ? String(format: L10n.text("海拔 %.0f m", "Elev %.0f m"), store.elevation)
                     : L10n.text("获取海拔中…", "Fetching…"))
                    .font(.caption.weight(.medium).monospacedDigit())
                    .foregroundStyle(store.metadataReady ? Color.primary : Color.secondary)
                Text(store.timezone)
                    .font(.caption2)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 9)
        .fireSkySurface(role: .overlay, cornerRadius: 12)
    }
}
