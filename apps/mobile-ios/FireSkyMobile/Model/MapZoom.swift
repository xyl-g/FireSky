import Foundation
import CoreGraphics

enum MapZoom {
    static func rect(_ current: CGRect, anchor: CGPoint, delta: Double,
                     precise: Bool, worldSize: Double) -> CGRect? {
        guard current.width.isFinite, current.height.isFinite,
              current.width > 0, current.height > 0,
              current.minX.isFinite, current.minY.isFinite,
              anchor.x.isFinite, anchor.y.isFinite, delta.isFinite,
              worldSize.isFinite, worldSize >= 256, delta != 0 else { return nil }
        let movement = min(1.2, max(-1.2, delta * (precise ? 0.008 : 0.18)))
        let lower = min(1.0, 256 / min(current.width, current.height))
        let upper = max(1.0, worldSize / max(current.width, current.height))
        let scale = min(upper, max(lower, exp(-movement)))
        let width = current.width * scale, height = current.height * scale
        guard width.isFinite, height.isFinite, width > 0, height > 0 else { return nil }
        // Anchor the geographic point under the pointer, not the map's centre.
        var x = anchor.x - (anchor.x - current.minX) * scale
        guard x.isFinite else { return nil }
        if x < -worldSize || x >= worldSize {
            x = x.truncatingRemainder(dividingBy: worldSize)
            if x < 0 { x += worldSize }
        }
        let rawY = anchor.y - (anchor.y - current.minY) * scale
        guard rawY.isFinite else { return nil }
        let y: Double
        if height >= worldSize {
            y = (worldSize - height) / 2
        } else {
            y = min(worldSize - height, max(0, rawY))
        }
        return CGRect(x: x, y: y, width: width, height: height)
    }
}
