import Foundation

enum ObservationDate {
    private static let lock = NSLock()
    private static var dateFormatters: [String: DateFormatter] = [:]
    private static let isoFractional: ISO8601DateFormatter = {
        let formatter = ISO8601DateFormatter()
        formatter.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return formatter
    }()
    private static let isoPlain: ISO8601DateFormatter = {
        let formatter = ISO8601DateFormatter()
        formatter.formatOptions = [.withInternetDateTime]
        return formatter
    }()
    private static let isoUTC: ISO8601DateFormatter = {
        let formatter = ISO8601DateFormatter()
        formatter.timeZone = TimeZone(secondsFromGMT: 0)
        formatter.formatOptions = [.withInternetDateTime]
        return formatter
    }()

    private static func cachedFormatter(pattern: String, timeZone: TimeZone, localeID: String) -> DateFormatter {
        let key = "\(pattern)|\(timeZone.identifier)|\(localeID)"
        if let existing = dateFormatters[key] {
            return existing
        }
        if dateFormatters.count >= 64 {
            dateFormatters.removeAll(keepingCapacity: true)
        }
        let formatter = DateFormatter()
        formatter.calendar = Calendar(identifier: .gregorian)
        formatter.locale = Locale(identifier: localeID)
        formatter.timeZone = timeZone
        formatter.dateFormat = pattern
        dateFormatters[key] = formatter
        return formatter
    }

    static func label(_ date: Date, timezone: String) -> String {
        format(date, timezone: timezone, pattern: "yyyy-MM-dd")
    }

    static func date(_ value: String, timezone: String) -> Date? {
        let tz = TimeZone(identifier: timezone) ?? .current
        lock.lock()
        defer { lock.unlock() }
        return cachedFormatter(pattern: "yyyy-MM-dd", timeZone: tz, localeID: "en_US_POSIX").date(from: value)
    }

    static func timeLabel(_ date: Date, timezone: String) -> String {
        format(date, timezone: timezone, pattern: "HH:mm")
    }

    private static func format(_ date: Date, timezone: String, pattern: String) -> String {
        let tz = TimeZone(identifier: timezone) ?? .current
        lock.lock()
        defer { lock.unlock() }
        return cachedFormatter(pattern: pattern, timeZone: tz, localeID: "en_US_POSIX").string(from: date)
    }

    /// Tolerates both plain and fractional-second ISO8601 stamps: engine task
    /// events carry `.300Z` while some receipts use whole seconds.
    static func parseISO(_ value: String) -> Date? {
        lock.lock()
        defer { lock.unlock() }
        if let date = isoFractional.date(from: value) { return date }
        return isoPlain.date(from: value)
    }

    static func formatISOUTC(_ date: Date) -> String {
        lock.lock()
        defer { lock.unlock() }
        return isoUTC.string(from: date)
    }

    fileprivate static func formatHistory(_ date: Date, timeZone: TimeZone) -> String {
        lock.lock()
        defer { lock.unlock() }
        return cachedFormatter(pattern: "MM-dd HH:mm", timeZone: timeZone, localeID: "zh_CN").string(from: date)
    }

    fileprivate static func formatMonthTitle(_ date: Date, timeZone: TimeZone, english: Bool) -> String {
        lock.lock()
        defer { lock.unlock() }
        let pattern = english ? "LLLL yyyy" : "yyyy年M月"
        let localeID = english ? "en_US" : "zh_CN"
        return cachedFormatter(pattern: pattern, timeZone: timeZone, localeID: localeID).string(from: date)
    }
}

/// UX #4：历史/同步时间戳统一本地化展示（本机时区，"MM-dd HH:mm"）。
/// 解析失败时原样返回，不吞掉信息；原始 UTC 串由调用方放进 help 提示。
func historyTimeText(_ iso: String, timeZone: TimeZone = .current) -> String {
    guard let date = ObservationDate.parseISO(iso) else { return iso }
    return ObservationDate.formatHistory(date, timeZone: timeZone)
}

struct ObservationMonth {
    let calendar: Calendar
    let start: Date

    init(containing date: Date, timezone: String) {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = TimeZone(identifier: timezone) ?? .current
        calendar.firstWeekday = 2
        calendar.locale = Locale(identifier: L10n.effective == .english ? "en_US" : "zh_CN")
        self.calendar = calendar
        self.start = calendar.dateInterval(of: .month, for: date)!.start
    }

    var title: String {
        ObservationDate.formatMonthTitle(start, timeZone: calendar.timeZone, english: L10n.effective == .english)
    }

    var weekdaySymbols: [String] {
        let symbols = calendar.shortStandaloneWeekdaySymbols
        let offset = max(0, min(symbols.count, calendar.firstWeekday - 1))
        return Array(symbols.dropFirst(offset)) + Array(symbols.prefix(offset))
    }

    var days: [Date] {
        let offset = (calendar.component(.weekday, from: start) - calendar.firstWeekday + 7) % 7
        let first = calendar.date(byAdding: .day, value: -offset, to: start)!
        return (0..<42).compactMap {
            let day = calendar.date(byAdding: .day, value: $0, to: first)!
            return calendar.date(bySettingHour: 12, minute: 0, second: 0, of: day)
        }
    }

    func moved(_ months: Int) -> Date {
        calendar.date(byAdding: .month, value: months, to: start)!
    }
}
