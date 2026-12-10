import CoreFoundation
import SwiftUI

private func parseSpectralHexColor(_ raw: String) -> Color? {
    let cleaned = raw.trimmingCharacters(in: CharacterSet.alphanumerics.inverted)
    guard cleaned.count == 6, let value = UInt64(cleaned, radix: 16) else { return nil }
    let r = Double((value >> 16) & 0xFF) / 255.0
    let g = Double((value >> 8) & 0xFF) / 255.0
    let b = Double(value & 0xFF) / 255.0
    return Color(red: r, green: g, blue: b)
}

private func spectralHHMM(_ iso: String?) -> String? {
    guard let iso, !iso.isEmpty else { return nil }
    if let tIdx = iso.firstIndex(of: "T") {
        let afterT = iso[iso.index(after: tIdx)...]
        if afterT.count >= 5 { return String(afterT.prefix(5)) }
    }
    return iso.count >= 16 ? String(iso.dropFirst(11).prefix(5)) : nil
}

private func resolvedModelForPayload(_ key: String, comparison: ForecastComparison, selectedModel: String) -> String {
    if comparison.report(selectedModel)?[key] is JSONObject { return selectedModel }
    return ForecastComparison.models.first(where: { comparison.report($0)?[key] is JSONObject }) ?? selectedModel
}

private func availableModelsForPayload(_ key: String, comparison: ForecastComparison) -> [String] {
    ForecastComparison.models.filter { comparison.report($0)?[key] is JSONObject }
}

private struct InlineModelSwitcher: View {
    let available: [String]
    let activeModel: String
    @Binding var selectedModel: String

    var body: some View {
        if available.count > 1 {
            HStack(spacing: 4) {
                ForEach(available, id: \.self) { model in
                    let isActive = model == activeModel
                    Button {
                        selectedModel = model
                    } label: {
                        Text(model.uppercased())
                            .fireSkyFont(size: 10, weight: .semibold, relativeTo: .caption)
                            .foregroundStyle(isActive ? Color.white : modelColor(model))
                            .padding(.horizontal, 7).padding(.vertical, 2.5)
                            .background(
                                isActive ? modelColor(model) : modelColor(model).opacity(0.12),
                                in: Capsule()
                            )
                    }
                    .buttonStyle(.plain)
                }
            }
        } else {
            Text(activeModel.uppercased())
                .fireSkyFont(size: 10, weight: .semibold, relativeTo: .caption)
                .foregroundStyle(modelColor(activeModel))
                .padding(.horizontal, 7).padding(.vertical, 2.5)
                .background(modelColor(activeModel).opacity(0.14), in: Capsule())
        }
    }
}

/// Responsive dual-column row placing Spectral Glow Palette and 16-Direction Azimuth Radar side by side.
struct WorkSpectralAndRadarRow: View {
    let comparison: ForecastComparison
    @Binding var selectedModel: String

    private var hasSpectral: Bool {
        !availableModelsForPayload("spectral_color", comparison: comparison).isEmpty
    }

    private var hasRadar: Bool {
        !availableModelsForPayload("azimuth_radar", comparison: comparison).isEmpty
    }

    var body: some View {
        if hasSpectral && hasRadar {
            ViewThatFits(in: .horizontal) {
                HStack(alignment: .top, spacing: 10) {
                    SpectralColorBannerView(comparison: comparison, selectedModel: $selectedModel)
                        .frame(minWidth: 340, maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                    AzimuthRadarView(comparison: comparison, selectedModel: $selectedModel)
                        .frame(minWidth: 380, maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                }
                VStack(spacing: 10) {
                    SpectralColorBannerView(comparison: comparison, selectedModel: $selectedModel)
                    AzimuthRadarView(comparison: comparison, selectedModel: $selectedModel)
                }
            }
        } else if hasSpectral || hasRadar {
            VStack(spacing: 10) {
                if hasSpectral {
                    SpectralColorBannerView(comparison: comparison, selectedModel: $selectedModel)
                }
                if hasRadar {
                    AzimuthRadarView(comparison: comparison, selectedModel: $selectedModel)
                }
            }
        }
    }
}

/// Physical CIE 1931 spectral glow strip and vertical sky gradient read strictly from backend `spectral_color`.
private struct SpectralColorBannerView: View {
    let comparison: ForecastComparison
    @Binding var selectedModel: String

    private var activeModel: String {
        resolvedModelForPayload("spectral_color", comparison: comparison, selectedModel: selectedModel)
    }

    private var availableModels: [String] {
        availableModelsForPayload("spectral_color", comparison: comparison)
    }

    private var spectral: JSONObject? {
        comparison.report(activeModel)?["spectral_color"] as? JSONObject
    }

    var body: some View {
        if let spectral {
            let peakHex = spectral["peak_hex"] as? String ?? "#E25822"
            let peakColor = parseSpectralHexColor(peakHex) ?? Color(red: 0.89, green: 0.35, blue: 0.13)
            let peakLabel = L10n.text(
                spectral["peak_label_zh"] as? String ?? "",
                spectral["peak_label_en"] as? String ?? ""
            )
            let gradientColors = (spectral["sky_gradient_hex"] as? [String] ?? [])
                .compactMap(parseSpectralHexColor)
            let steps = spectral["steps"] as? [JSONObject] ?? []
            let peakTime = spectralHHMM(spectral["peak_time_local"] as? String)
                ?? spectralHHMM(comparison.report(activeModel)?["best_time_local"] as? String)

            VStack(alignment: .leading, spacing: 8) {
                HStack(alignment: .center, spacing: 8) {
                    Text(L10n.text("光谱预测云色 · CIE 1931", "Spectral Glow Palette · CIE 1931"))
                        .fireSkyFont(size: 12.5, weight: .semibold)
                    Spacer()
                    InlineModelSwitcher(
                        available: availableModels,
                        activeModel: activeModel,
                        selectedModel: $selectedModel
                    )
                }

                HStack(alignment: .center, spacing: 11) {
                    skyProfileSwatch(gradientColors: gradientColors, fallback: peakColor)

                    VStack(alignment: .leading, spacing: 7) {
                        HStack(alignment: .center, spacing: 6) {
                            RoundedRectangle(cornerRadius: 4)
                                .fill(peakColor)
                                .frame(width: 12, height: 12)
                                .overlay {
                                    RoundedRectangle(cornerRadius: 4)
                                        .strokeBorder(.white.opacity(0.45), lineWidth: 0.8)
                                }
                            Text(peakLabel.isEmpty ? peakHex : peakLabel)
                                .fireSkyFont(size: 12.5, weight: .semibold)
                            Text(peakHex)
                                .fireSkyFont(size: 10, weight: .medium, relativeTo: .caption)
                                .monospacedDigit()
                                .foregroundStyle(.secondary)
                                .padding(.horizontal, 6).padding(.vertical, 1.5)
                                .background(Color.primary.opacity(0.06), in: Capsule())
                            Spacer(minLength: 4)
                            if let peakTime {
                                Text(L10n.text("峰值 \(peakTime)", "Peak \(peakTime)"))
                                    .fireSkyFont(size: 10, weight: .medium, relativeTo: .caption)
                                    .monospacedDigit()
                                    .foregroundStyle(.secondary)
                            }
                        }

                        if !steps.isEmpty {
                            spectralTimelineSection(steps: steps, peakColor: peakColor)
                        }

                        spectralTelemetryFooter(spectral: spectral)
                        Text(L10n.text("云端入射光谱示意，不代表地面可见性",
                                       "Illustrative incident spectrum at cloud height; not observer visibility"))
                            .font(.system(size: 9.5)).foregroundStyle(.secondary)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
            .padding(11)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .workSurface()
        }
    }

    private func skyProfileSwatch(gradientColors: [Color], fallback: Color) -> some View {
        let colors = gradientColors.count >= 2 ? gradientColors : [fallback.opacity(0.35), fallback]
        return ZStack {
            RoundedRectangle(cornerRadius: 10)
                .fill(LinearGradient(colors: colors, startPoint: .top, endPoint: .bottom))
                .overlay {
                    RoundedRectangle(cornerRadius: 10)
                        .strokeBorder(Color.white.opacity(0.22), lineWidth: 0.8)
                }
            VStack {
                Text(L10n.text("天顶", "Zenith"))
                    .fireSkyFont(size: 9, weight: .medium)
                    .foregroundStyle(.white.opacity(0.82))
                Spacer()
                Text(L10n.text("地平线", "Horizon"))
                    .fireSkyFont(size: 9, weight: .medium)
                    .foregroundStyle(.white.opacity(0.92))
                    .shadow(color: .black.opacity(0.45), radius: 2, y: 1)
            }
            .padding(.vertical, 7)
        }
        .frame(width: 60, height: 108)
    }

    private func spectralTimelineSection(steps: [JSONObject], peakColor: Color) -> some View {
        let peakIdx = steps.firstIndex(where: {
            guard let flag = $0["is_peak"] as? NSNumber,
                  CFGetTypeID(flag) == CFBooleanGetTypeID() else { return false }
            return flag.boolValue
        }) ?? (steps.count / 2)
        return VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 1) {
                ForEach(Array(steps.enumerated()), id: \.offset) { idx, step in
                    let hex = step["hex"] as? String ?? "#E25822"
                    let cellColor = parseSpectralHexColor(hex) ?? peakColor
                    let isPeak = idx == peakIdx
                    Rectangle()
                        .fill(cellColor)
                        .frame(maxWidth: .infinity, minHeight: 18, maxHeight: 18)
                        .overlay {
                            if isPeak {
                                Rectangle()
                                    .fill(Color.white.opacity(0.92))
                                    .frame(width: 2)
                                    .shadow(color: .black.opacity(0.4), radius: 1)
                            }
                        }
                }
            }
            .clipShape(RoundedRectangle(cornerRadius: 6))
            .overlay {
                RoundedRectangle(cornerRadius: 6)
                    .strokeBorder(Color.white.opacity(0.22), lineWidth: 0.8)
            }

            spectralAxisLabels(steps: steps, peakIdx: peakIdx)
        }
    }

    private func spectralAxisLabels(steps: [JSONObject], peakIdx: Int) -> some View {
        let startText = stepAxisLabel(steps.first, fallbackPrefix: L10n.text("起", "Start"))
        let peakText = stepAxisLabel(steps[safe: peakIdx], fallbackPrefix: L10n.text("峰值", "Peak"))
        let endText = stepAxisLabel(steps.last, fallbackPrefix: L10n.text("止", "End"))
        return HStack {
            Text(startText)
            Spacer()
            if steps.count >= 3, peakIdx > 0, peakIdx < steps.count - 1 {
                Text(peakText).fontWeight(.semibold).foregroundStyle(.primary)
                Spacer()
            }
            Text(endText)
        }
        .fireSkyFont(size: 10, relativeTo: .caption)
        .foregroundStyle(.secondary)
        .monospacedDigit()
    }

    private func stepAxisLabel(_ step: JSONObject?, fallbackPrefix: String) -> String {
        guard let step else { return fallbackPrefix }
        if let hhmm = spectralHHMM(step["valid_time_local"] as? String) {
            return hhmm
        }
        if let rawOffset = finiteSpectralDouble(step["offset_minutes"]),
           (-100_000.0...100_000.0).contains(rawOffset) {
            let offset = Int(rawOffset.rounded())
            return offset == 0 ? fallbackPrefix : (offset > 0 ? "+\(offset)m" : "\(offset)m")
        }
        return fallbackPrefix
    }

    private func spectralTelemetryFooter(spectral: JSONObject) -> some View {
        var parts: [String] = []
        if let solarElev = finiteSpectralDouble(spectral["solar_elevation_deg"]) {
            parts.append(String(format: L10n.text("太阳仰角 %.1f°", "Elev %.1f°"), solarElev))
        }
        if let solarAz = finiteSpectralDouble(spectral["solar_azimuth_deg"]) {
            parts.append(String(format: L10n.text("太阳方位 %.0f°", "Az %.0f°"), solarAz))
        }
        if let cloudBase = finiteSpectralDouble(spectral["cloud_base_km"]) {
            parts.append(String(format: L10n.text("云底 %.1f km", "Base %.1f km"), cloudBase))
        }
        if let aod = finiteSpectralDouble(spectral["aod550"]) {
            parts.append(String(format: "AOD %.2f", aod))
        }
        return Text(parts.joined(separator: " · "))
            .fireSkyFont(size: 10, relativeTo: .caption)
            .foregroundStyle(.secondary)
            .monospacedDigit()
            .lineLimit(2)
            .fixedSize(horizontal: false, vertical: true)
    }
}

private func finiteSpectralDouble(_ value: Any?) -> Double? {
    guard let number = value as? NSNumber,
          CFGetTypeID(number) != CFBooleanGetTypeID(),
          number.doubleValue.isFinite else {
        return nil
    }
    return number.doubleValue
}

private func normalizedAzimuth(_ value: Double) -> Double {
    guard value.isFinite else { return 270.0 }
    let rem = value.truncatingRemainder(dividingBy: 360.0)
    return rem < 0 ? rem + 360.0 : rem
}

private extension Array {
    subscript(safe index: Int) -> Element? {
        indices.contains(index) ? self[index] : nil
    }
}

/// 16-direction polar azimuth glow radar rendered from backend `azimuth_radar` (`0.0...1.0` scale).
private struct AzimuthRadarView: View {
    let comparison: ForecastComparison
    @Binding var selectedModel: String

    private struct BearingItem {
        let deg: Double
        let label: String
        let score: Double
        let canvas: Double
        let lowBlock: Double
    }

    private var activeModel: String {
        resolvedModelForPayload("azimuth_radar", comparison: comparison, selectedModel: selectedModel)
    }

    private var availableModels: [String] {
        availableModelsForPayload("azimuth_radar", comparison: comparison)
    }

    private var radar: JSONObject? {
        comparison.report(activeModel)?["azimuth_radar"] as? JSONObject
    }

    var body: some View {
        if let radar {
            let bearings = parseBearings(radar["bearings"] as? [JSONObject] ?? [])
            let solarAz = normalizedAzimuth(finiteSpectralDouble(radar["solar_azimuth_deg"]) ?? 270)
            let bestAz = normalizedAzimuth(finiteSpectralDouble(radar["best_azimuth_deg"]) ?? 270)
            let bestDir = L10n.text(radar["best_direction_zh"] as? String ?? "", radar["best_direction_en"] as? String ?? "")
            let bestScore = min(1.0, max(0.0, finiteSpectralDouble(radar["best_score"]) ?? 0))
            let recommendation = L10n.text(radar["recommendation_zh"] as? String ?? "", radar["recommendation_en"] as? String ?? "")
            let topThree = Array(bearings.sorted { $0.score > $1.score }.prefix(3))

            VStack(alignment: .leading, spacing: 8) {
                HStack(alignment: .center, spacing: 8) {
                    Text(L10n.text("16 方位云场参考", "16-Direction Cloud-Field Reference"))
                        .fireSkyFont(size: 12.5, weight: .semibold)
                    Spacer()
                    InlineModelSwitcher(
                        available: availableModels,
                        activeModel: activeModel,
                        selectedModel: $selectedModel
                    )
                }

                HStack(alignment: .center, spacing: 12) {
                    radarCompass(bearings: bearings, solarAz: solarAz, bestAz: bestAz, bestScore: bestScore)

                    VStack(alignment: .leading, spacing: 6) {
                        HStack(spacing: 6) {
                            Label {
                                Text(String(format: L10n.text("参考 %@ (%.0f°)", "Reference %@ (%.0f°)"), bestDir, bestAz))
                                    .fireSkyFont(size: 12.5, weight: .semibold).monospacedDigit()
                            } icon: {
                                Circle().fill(Color(red: 0.88, green: 0.31, blue: 0.15)).frame(width: 7, height: 7)
                            }
                            Text(String(format: L10n.text("指数 %.0f", "Index %.0f"), bestScore * 100.0))
                                .fireSkyFont(size: 10.5, weight: .semibold, relativeTo: .caption).monospacedDigit()
                                .foregroundStyle(.orange)
                                .padding(.horizontal, 6).padding(.vertical, 1.5)
                                .background(Color.orange.opacity(0.14), in: Capsule())
                        }

                        Label {
                            Text(String(format: L10n.text("太阳方位角 %.0f°", "Solar azimuth %.0f°"), solarAz))
                                .fireSkyFont(size: 10.5, relativeTo: .caption).foregroundStyle(.secondary).monospacedDigit()
                        } icon: {
                            Circle()
                                .fill(Color(red: 0.96, green: 0.65, blue: 0.14))
                                .overlay(Circle().strokeBorder(.white.opacity(0.8), lineWidth: 0.8))
                                .frame(width: 7, height: 7)
                        }

                        if !recommendation.isEmpty {
                            Text(recommendation)
                                .fireSkyFont(size: 10.5, relativeTo: .caption)
                                .foregroundStyle(.secondary)
                                .fixedSize(horizontal: false, vertical: true)
                        }

                        if !topThree.isEmpty {
                            topBearingsList(topThree)
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
            .padding(11)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .workSurface()
        }
    }

    private func parseBearings(_ raw: [JSONObject]) -> [BearingItem] {
        raw.compactMap { entry in
            guard let rawDeg = finiteSpectralDouble(entry["deg"]),
                  let rawScore = finiteSpectralDouble(entry["score"]) else { return nil }
            let deg = normalizedAzimuth(rawDeg)
            let label = L10n.text(entry["label_zh"] as? String ?? "", entry["label_en"] as? String ?? "")
            let canvas = min(1.0, max(0.0, finiteSpectralDouble(entry["canvas"]) ?? 0))
            let lowBlock = min(1.0, max(0.0, finiteSpectralDouble(entry["low_block"]) ?? 0))
            return BearingItem(
                deg: deg,
                label: label.isEmpty ? String(format: "%.0f°", deg) : label,
                score: min(1.0, max(0.0, rawScore)),
                canvas: canvas,
                lowBlock: lowBlock
            )
        }
        .sorted { $0.deg < $1.deg }
    }

    private func radarCompass(bearings: [BearingItem], solarAz: Double, bestAz: Double, bestScore: Double) -> some View {
        ZStack {
            Canvas { ctx, size in
                let center = CGPoint(x: size.width / 2, y: size.height / 2)
                let radius = min(size.width, size.height) * 0.36

                for frac in [0.33, 0.66, 1.0] {
                    let r = radius * frac
                    let rect = CGRect(x: center.x - r, y: center.y - r, width: r * 2, height: r * 2)
                    ctx.stroke(Path(ellipseIn: rect), with: .color(.secondary.opacity(frac == 1.0 ? 0.30 : 0.18)), lineWidth: 0.8)
                }

                for step in 0..<8 {
                    let rad = (Double(step) * 45.0 - 90.0) * .pi / 180.0
                    let end = CGPoint(x: center.x + cos(rad) * radius, y: center.y + sin(rad) * radius)
                    var line = Path()
                    line.move(to: center)
                    line.addLine(to: end)
                    ctx.stroke(line, with: .color(.secondary.opacity(step % 2 == 0 ? 0.24 : 0.12)), lineWidth: 0.7)
                }

                let points: [CGPoint] = bearings.map { entry in
                    let rad = (entry.deg - 90.0) * .pi / 180.0
                    let r = radius * max(0.06, entry.score)
                    return CGPoint(x: center.x + cos(rad) * r, y: center.y + sin(rad) * r)
                }
                if points.count >= 3 {
                    var poly = Path()
                    poly.addLines(points)
                    poly.closeSubpath()
                    ctx.fill(poly, with: .color(Color.orange.opacity(0.28)))
                    ctx.stroke(poly, with: .color(Color.orange), lineWidth: 1.8)
                }

                let sunRad = (solarAz - 90.0) * .pi / 180.0
                let sunPt = CGPoint(x: center.x + cos(sunRad) * radius, y: center.y + sin(sunRad) * radius)
                var sunRay = Path()
                sunRay.move(to: center)
                sunRay.addLine(to: sunPt)
                ctx.stroke(
                    sunRay,
                    with: .color(Color(red: 0.96, green: 0.65, blue: 0.14).opacity(0.75)),
                    style: StrokeStyle(lineWidth: 1.2, dash: [4, 3])
                )

                let bestRad = (bestAz - 90.0) * .pi / 180.0
                let bestR = radius * max(0.10, bestScore)
                let bestPt = CGPoint(x: center.x + cos(bestRad) * bestR, y: center.y + sin(bestRad) * bestR)
                let bestColor = Color(red: 0.88, green: 0.31, blue: 0.15)
                var bestRay = Path()
                bestRay.move(to: center)
                bestRay.addLine(to: bestPt)
                ctx.stroke(bestRay, with: .color(bestColor.opacity(0.9)), lineWidth: 1.6)
                let bestDot = CGRect(x: bestPt.x - 4.5, y: bestPt.y - 4.5, width: 9, height: 9)
                ctx.fill(Path(ellipseIn: bestDot), with: .color(bestColor))
                ctx.stroke(Path(ellipseIn: bestDot), with: .color(.white.opacity(0.9)), lineWidth: 1.0)

                let sunDot = CGRect(x: sunPt.x - 5, y: sunPt.y - 5, width: 10, height: 10)
                ctx.fill(Path(ellipseIn: sunDot), with: .color(Color(red: 0.96, green: 0.65, blue: 0.14)))
                ctx.stroke(Path(ellipseIn: sunDot), with: .color(.white.opacity(0.95)), lineWidth: 1.2)
            }
            .frame(width: 146, height: 146)

            VStack {
                Text("N").fireSkyFont(size: 9.5, weight: .semibold).foregroundStyle(.secondary)
                Spacer()
                Text("S").fireSkyFont(size: 9.5, weight: .semibold).foregroundStyle(.secondary)
            }
            HStack {
                Text("W").fireSkyFont(size: 9.5, weight: .semibold).foregroundStyle(.secondary)
                Spacer()
                Text("E").fireSkyFont(size: 9.5, weight: .semibold).foregroundStyle(.secondary)
            }
        }
        .frame(width: 150, height: 150)
    }

    private func topBearingsList(_ items: [BearingItem]) -> some View {
        VStack(alignment: .leading, spacing: 5) {
            ForEach(Array(items.enumerated()), id: \.offset) { _, item in
                VStack(alignment: .leading, spacing: 2) {
                    HStack(spacing: 6) {
                        Text(item.label)
                            .fireSkyFont(size: 10.5, weight: .semibold, relativeTo: .caption)
                            .lineLimit(1)
                            .frame(width: 50, alignment: .leading)
                        GeometryReader { geo in
                            let safeWidth = geo.size.width.isFinite && geo.size.width > 0 ? geo.size.width : 0
                            ZStack(alignment: .leading) {
                                Capsule().fill(Color.primary.opacity(0.08))
                                Capsule().fill(Color.orange.opacity(0.85))
                                    .frame(width: max(4, safeWidth * item.score))
                            }
                        }
                        .frame(minWidth: 72, maxWidth: 136, minHeight: 5, maxHeight: 5)
                        Text(String(format: "%.0f", item.score * 100.0))
                            .fireSkyFont(size: 11, weight: .medium, relativeTo: .caption)
                            .monospacedDigit()
                            .frame(width: 34, alignment: .trailing)
                    }
                    Text(String(format: L10n.text("云幕 %.0f%% · 近场低云 %.0f%%", "Canvas %.0f%% · Low %.0f%%"),
                                item.canvas * 100.0, item.lowBlock * 100.0))
                        .fireSkyFont(size: 10, relativeTo: .caption)
                        .foregroundStyle(.secondary)
                        .monospacedDigit()
                        .lineLimit(1)
                }
            }
        }
        .padding(.top, 2)
    }
}

/// Read-only unified GFS vs EC score composition panel. Every value is read directly
/// from the backend report (quality_components / report fields); nothing is recomputed.
