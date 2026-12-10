import Foundation

enum ObservationDate {
    private static let lock = NSLock()
    private static var dateFormatters: [String: DateFormatter] = [:]
    private static let isoFractional: ISO8601DateFormatter = {
        let formatter = ISO8601DateFormatter()
        formatter.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return formatter
    }()
    private static let isoWholeSecond: ISO8601DateFormatter = {
        let formatter = ISO8601DateFormatter()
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
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = timeZone
        let formatter = DateFormatter()
        formatter.calendar = calendar
        formatter.locale = Locale(identifier: localeID)
        formatter.timeZone = timeZone
        formatter.isLenient = false
        formatter.dateFormat = pattern
        dateFormatters[key] = formatter
        return formatter
    }

    static func label(_ date: Date, timezone: String) -> String {
        format(date, timezone: timezone, pattern: "yyyy-MM-dd")
    }

    /// "yyyy-MM-dd" → Date（严格校验日历合法性并锚定正午，规避夏令时午夜跳变）。
    static func date(_ value: String, timezone: String) -> Date? {
        let bytes = Array(value.utf8)
        guard bytes.count == 10,
              bytes[4] == UInt8(ascii: "-"),
              bytes[7] == UInt8(ascii: "-"),
              bytes.enumerated().allSatisfy({ idx, ch in idx == 4 || idx == 7 || (ch >= UInt8(ascii: "0") && ch <= UInt8(ascii: "9")) }) else {
            return nil
        }
        guard let year = Int(value.prefix(4)),
              let month = Int(value.dropFirst(5).prefix(2)),
              let day = Int(value.suffix(2)),
              year >= 1 else {
            return nil
        }
        let tz = TimeZone(identifier: timezone) ?? .current
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = tz
        var comps = DateComponents()
        comps.calendar = calendar
        comps.timeZone = tz
        comps.year = year
        comps.month = month
        comps.day = day
        comps.hour = 12
        comps.minute = 0
        comps.second = 0
        guard comps.isValidDate(in: calendar),
              let resolved = calendar.date(from: comps) else {
            return nil
        }
        return resolved
    }

    static func timeLabel(_ date: Date, timezone: String) -> String {
        format(date, timezone: timezone, pattern: "HH:mm")
    }

    /// ISO8601 时间戳 → Date（任务历史/事件；线程安全锁保护，兼容小数秒 `.300Z` 变体）。
    static func timestamp(_ value: String) -> Date? {
        lock.lock()
        defer { lock.unlock() }
        if let date = isoFractional.date(from: value) {
            return date
        }
        return isoWholeSecond.date(from: value)
    }

    static func parseISO(_ value: String) -> Date? {
        timestamp(value)
    }

    private static func format(_ date: Date, timezone: String, pattern: String) -> String {
        let tz = TimeZone(identifier: timezone) ?? .current
        lock.lock()
        defer { lock.unlock() }
        return cachedFormatter(pattern: pattern, timeZone: tz, localeID: "en_US_POSIX").string(from: date)
    }

    fileprivate static func formatMonthTitle(_ date: Date, timeZone: TimeZone, english: Bool) -> String {
        lock.lock()
        defer { lock.unlock() }
        let pattern = english ? "LLLL yyyy" : "yyyy年M月"
        let localeID = english ? "en_US" : "zh_CN"
        return cachedFormatter(pattern: pattern, timeZone: timeZone, localeID: localeID).string(from: date)
    }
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
        self.start = calendar.dateInterval(of: .month, for: date)?.start ?? date
    }

    var title: String {
        ObservationDate.formatMonthTitle(start, timeZone: calendar.timeZone, english: L10n.effective == .english)
    }

    var days: [Date] {
        let offset = (calendar.component(.weekday, from: start) - calendar.firstWeekday + 7) % 7
        guard let first = calendar.date(byAdding: .day, value: -offset, to: start) else { return [] }
        return (0..<42).compactMap {
            guard let day = calendar.date(byAdding: .day, value: $0, to: first) else { return nil }
            return calendar.date(bySettingHour: 12, minute: 0, second: 0, of: day) ?? day
        }
    }

    func moved(_ months: Int) -> Date {
        calendar.date(byAdding: .month, value: months, to: start) ?? start
    }
}
