import CoreFoundation
import Foundation

struct DownloadProbeRow: Identifiable {
    let source: String
    let title: String
    var state = "waiting"
    var detail = L10n.text("尚未探测", "Not probed yet")
    var host = ""
    var bytes = 0
    var elapsedMS = 0
    var id: String { source }
    var passed: Bool { state == "passed" }
    var active: Bool { state == "testing" }
    var label: String {
        switch state {
        case "waiting": L10n.text("未探测", "Waiting")
        case "testing": L10n.text("探测中", "Testing")
        case "passed": L10n.text("下载验证通过", "Verified")
        case "not_configured": L10n.text("未配置", "Not configured")
        case "timeout": L10n.text("超时，未验证", "Timed out")
        case "cancelled": L10n.text("已取消", "Cancelled")
        default: L10n.text("未通过", "Failed")
        }
    }
    var symbol: String {
        passed ? "checkmark.circle.fill" : state == "waiting" ? "circle.dotted" :
            state == "cancelled" ? "stop.circle" : "exclamationmark.triangle"
    }
    var measurement: String {
        let clampedBytes = Int64(max(0, bytes))
        let seconds = Double(max(0, elapsedMS)) / 1000.0
        let size = ByteCountFormatter.string(fromByteCount: clampedBytes, countStyle: .file)
        return L10n.text(
            "\(size) · \(String(format: "%.1f", seconds)) 秒",
            "\(size) · \(String(format: "%.1f", seconds)) s"
        )
    }
    static var initial: [Self] { initial(aerosolSource: "cams") }
    static func initial(aerosolSource: String) -> [Self] {
        [Self(source: "gfs", title: "GFS · NOAA NOMADS"),
         Self(source: "ec", title: "EC · ECMWF Open Data"),
         Self(source: "cams", title: aerosolSource == "geos-fp"
            ? "GEOS-FP · NASA HTTPS"
            : "CAMS · Copernicus ADS")]
    }
    init(source: String, title: String) { self.source = source; self.title = title }
    init?(_ json: [String: Any]) {
        guard let source = json["source"] as? String,
              Self.initial.contains(where: { $0.source == source }) else { return nil }
        self.source = source
        title = json["title"] as? String ?? source.uppercased()
        state = json["state"] as? String ?? "error"
        detail = json["detail"] as? String ?? ""
        host = json["host"] as? String ?? ""
        bytes = Self.nonNegativeInt(json["bytes_received"])
        elapsedMS = Self.nonNegativeInt(json["elapsed_ms"])
    }

    private static func nonNegativeInt(_ value: Any?) -> Int {
        guard let number = value as? NSNumber,
              CFGetTypeID(number) != CFBooleanGetTypeID(),
              number.doubleValue.isFinite,
              number.doubleValue >= 0 else {
            return 0
        }
        let clamped = min(number.doubleValue.rounded(), Double(Int.max / 2))
        return Int(clamped)
    }
}
