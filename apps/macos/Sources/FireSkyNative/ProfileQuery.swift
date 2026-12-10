import CoreFoundation
import Foundation

/// Builds and validates immutable profile queries against one published result.
/// The descriptor is copied from the Rust result; no new forecast or download
/// is started when a profile is selected.
struct ProfileQueryRequest: Sendable {
    let resultID: String
    let sourceBytes: Int64
    let sourceSHA256: String
    let model: String
    let lat: Double
    let lon: Double
    let validTimeUTC: String
    let cycleUTC: String

    var params: [String: Any] {
        [
            "result_id": resultID,
            "source_identity": ["bytes": sourceBytes, "sha256": sourceSHA256],
            "model_source": model,
            "lat": lat,
            "lon": lon,
            "valid_time_utc": validTimeUTC,
        ]
    }
}

enum ProfileQueryBuilder {
    static func pointRequest(report: [String: Any], model: String,
                             lat: Double, lon: Double, localTime: String) -> ProfileQueryRequest? {
        let observer = (report["cross_section"] as? [String: Any])?["observer"] as? [String: Any]
        if let observer {
            guard let frozenLat = number(observer["lat"]),
                  let frozenLon = number(observer["lon"]) else { return nil }
            return request(report: report, model: model, lat: frozenLat, lon: frozenLon,
                           localTime: localTime)
        }
        return request(report: report, model: model, lat: lat, lon: lon, localTime: localTime)
    }

    static func request(report: [String: Any], model: String,
                        lat: Double, lon: Double, localTime: String) -> ProfileQueryRequest? {
        guard ["gfs", "ec", "satellite"].contains(model),
              lat.isFinite, (-90...90).contains(lat),
              lon.isFinite, (-180...180).contains(lon),
              let source = report["profile_source"] as? [String: Any],
              source["contract"] as? String == "rust-desktop-profile-source-v1",
              source["available"] as? Bool == true,
              source["query_method"] as? String == "profile_query",
              source["model_source"] as? String == model,
              source["profile_kind"] as? String == (model == "satellite"
                  ? "satellite-step-solar-path-diagnostic" : "model-pressure-cross-section"),
              let cycle = source["cycle_utc"] as? String,
              let cycleInstant = parseExactUTC(cycle),
              let resultID = source["result_id"] as? String,
              isHex64(resultID),
              let identity = source["source_identity"] as? [String: Any],
              let bytes = integer(identity["bytes"]), bytes >= 0,
              let sha = identity["sha256"] as? String, isHex64(sha),
              let validInstant = parseExactUTC(localTime) else {
            return nil
        }
        return ProfileQueryRequest(
            resultID: resultID,
            sourceBytes: bytes,
            sourceSHA256: sha,
            model: model,
            lat: lat,
            lon: lon,
            validTimeUTC: formatUTC(validInstant),
            cycleUTC: formatUTC(cycleInstant)
        )
    }

    static func responseMatches(_ response: [String: Any],
                                request: ProfileQueryRequest) -> Bool {
        guard response["contract"] as? String == "rust-desktop-profile-query-v1",
              response["result_id"] as? String == request.resultID,
              response["model_source"] as? String == request.model,
              let lat = number(response["lat"]),
              let lon = number(response["lon"]),
              abs(lat - request.lat) <= 0.000001,
              abs(lon - request.lon) <= 0.000001,
              let identity = response["source_identity"] as? [String: Any],
              integer(identity["bytes"]) == request.sourceBytes,
              identity["sha256"] as? String == request.sourceSHA256,
              let responseTime = response["valid_time_utc"] as? String,
              sameUTC(request.validTimeUTC, responseTime) else {
            return false
        }
        return true
    }

    static func sameUTC(_ lhs: String, _ rhs: String) -> Bool {
        guard let left = parseExactUTC(lhs), let right = parseExactUTC(rhs) else { return false }
        let secDiff = left.epochSeconds - right.epochSeconds
        guard abs(secDiff) <= 1 else { return false }
        let nanoDiff = secDiff * 1_000_000_000 + (left.nanos - right.nanos)
        return abs(nanoDiff) <= 1_000
    }

    private struct ExactUTC {
        let epochSeconds: Int64
        let nanos: Int64
        let rawFraction: String?
    }

    private static func number(_ value: Any?) -> Double? {
        if let value = value as? NSNumber {
            guard CFGetTypeID(value) != CFBooleanGetTypeID(),
                  value.doubleValue.isFinite else { return nil }
            return value.doubleValue
        }
        if let value = value as? Double, value.isFinite { return value }
        if let value = value as? Int { return Double(value) }
        return nil
    }

    private static func integer(_ value: Any?) -> Int64? {
        if let value = value as? NSNumber {
            guard CFGetTypeID(value) != CFBooleanGetTypeID() else { return nil }
            let raw = value.doubleValue
            guard raw.isFinite,
                  raw >= Double(Int64.min),
                  raw < 9_223_372_036_854_775_808.0,
                  raw.rounded(.towardZero) == raw else { return nil }
            return value.int64Value
        }
        if let value = value as? Int { return Int64(value) }
        if let value = value as? Int64 { return value }
        return nil
    }

    private static func safeEpochSeconds(_ date: Date) -> Int64? {
        let ts = date.timeIntervalSince1970
        guard ts.isFinite,
              ts >= Double(Int64.min / 2),
              ts <= Double(Int64.max / 2) else { return nil }
        return Int64(ts.rounded())
    }

    private static func isHex64(_ value: String) -> Bool {
        value.count == 64 && value.unicodeScalars.allSatisfy {
            ($0.value >= 48 && $0.value <= 57) || ($0.value >= 97 && $0.value <= 102)
        }
    }

    private static func parseExactUTC(_ value: String) -> ExactUTC? {
        guard let tIndex = value.firstIndex(where: { $0 == "T" || $0 == "t" }) else {
            return nil
        }
        let timeSlice = value[value.index(after: tIndex)...]
        if let dotIndex = timeSlice.firstIndex(of: ".") {
            let beforeDot = value[..<dotIndex]
            let afterDot = value[value.index(after: dotIndex)...]
            let digits = afterDot.prefix(while: { $0.isASCII && $0.isNumber })
            guard !digits.isEmpty else { return nil }
            let tzSuffix = afterDot.dropFirst(digits.count)
            guard !tzSuffix.isEmpty else { return nil }
            let wholeISO = String(beforeDot) + String(tzSuffix)
            guard let wholeDate = ObservationDate.parseISO(wholeISO),
                  let epochSeconds = safeEpochSeconds(wholeDate) else { return nil }
            let clampedDigits = String(digits.prefix(9))
            let padded = clampedDigits + String(repeating: "0", count: max(0, 9 - clampedDigits.count))
            guard let nanos = Int64(padded) else { return nil }
            return ExactUTC(epochSeconds: epochSeconds, nanos: nanos, rawFraction: clampedDigits)
        }
        guard let wholeDate = ObservationDate.parseISO(value),
              let epochSeconds = safeEpochSeconds(wholeDate) else { return nil }
        return ExactUTC(epochSeconds: epochSeconds, nanos: 0, rawFraction: nil)
    }

    private static func formatUTC(_ exact: ExactUTC) -> String {
        let seconds = ObservationDate.formatISOUTC(Date(timeIntervalSince1970: TimeInterval(exact.epochSeconds)))
        let fraction = exact.rawFraction ?? "000"
        return String(seconds.dropLast()) + "." + fraction + "Z"
    }

}
