import AppKit
import Foundation
import UserNotifications

/// 基于已发布结果快照的本地提醒。只负责系统通知授权与调度，
/// 不重新计算任何观测指数、最佳时刻或推荐窗口。
@MainActor
final class ReminderCenter: ObservableObject {
    enum Permission: String {
        case unknown
        case notDetermined
        case authorized
        case denied
    }

    struct Scheduled: Codable {
        let identifier: String
        let key: String
        let title: String
        let body: String
        let fireDate: Date
        let minutesBefore: Int
        let timeZoneIdentifier: String
    }

    @Published private(set) var permission: Permission = .unknown
    @Published private(set) var scheduled: Scheduled?

    private let center: UNUserNotificationCenter?
    private let defaults = UserDefaults.standard
    private let storageKey = "firesky.reminder.current"
    private var scheduleRevision: UInt64 = 0

    init() {
        // UNUserNotificationCenter 要求真实 .app bundle；裸测试可执行文件只保留状态显示，
        // 不伪造系统授权或通知注册。
        center = Bundle.main.bundleURL.pathExtension == "app" ? .current() : nil
        let env = ProcessInfo.processInfo.environment
        if let override = env["FIRESKY_TEST_REMINDER_PERMISSION"].flatMap(Permission.init(rawValue:)) {
            permission = override
        } else if center != nil {
            refreshPermission()
        } else {
            permission = .denied
        }
        if env["FIRESKY_TEST_REMINDER_SCHEDULED"] == "1" {
            scheduled = Scheduled(identifier: "firesky.test.scheduled",
                                  key: "ui-fixture",
                                  title: "FireSky 观测提醒（界面测试）",
                                  body: "界面测试提醒，不代表真实通知。",
                                  fireDate: Date().addingTimeInterval(30 * 60),
                                  minutesBefore: 30,
                                  timeZoneIdentifier: "Asia/Shanghai")
        } else {
            loadScheduled()
        }
    }

    func refreshPermission() {
        guard let center else { return }
        center.getNotificationSettings { [weak self] settings in
            let value: Permission
            switch settings.authorizationStatus {
            case .authorized, .provisional, .ephemeral:
                value = .authorized
            case .denied:
                value = .denied
            case .notDetermined:
                value = .notDetermined
            @unknown default:
                value = .denied
            }
            DispatchQueue.main.async { self?.permission = value }
        }
    }

    func requestAuthorization(completion: @escaping (Bool) -> Void) {
        guard let center else {
            completion(false)
            return
        }
        center.requestAuthorization(options: [.alert, .sound]) { [weak self] granted, error in
            DispatchQueue.main.async {
                self?.permission = granted && error == nil ? .authorized : .denied
                completion(granted && error == nil)
            }
        }
    }

    /// 调度一条一次性提醒；调用方负责提供已经来自 Rust 报告的最佳时刻。
    func schedule(key: String, title: String, body: String, fireDate: Date,
                  minutesBefore: Int, timeZone: TimeZone,
                  completion: @escaping (Bool, String?) -> Void) {
        guard let center, permission == .authorized else {
            completion(
                false,
                center == nil
                    ? L10n.text("当前运行环境不支持系统通知。", "System notifications are not available in this runtime.")
                    : L10n.text("尚未获得通知权限。", "Notification permission has not been granted.")
            )
            return
        }
        let safeMinutes = min(max(minutesBefore, 0), 24 * 60)
        let triggerDate = fireDate.addingTimeInterval(-Double(safeMinutes) * 60.0)
        let interval = triggerDate.timeIntervalSinceNow
        guard interval.isFinite, interval >= 60, interval <= 366 * 86_400 else {
            completion(
                false,
                L10n.text("该结果的最佳时刻已过或超出有效提醒窗口，无法设置提醒。",
                          "The best observation time has passed or is outside the valid reminder window.")
            )
            return
        }

        scheduleRevision &+= 1
        let revision = scheduleRevision
        let identifier = "firesky.reminder.\(UUID().uuidString)"
        let content = UNMutableNotificationContent()
        content.title = title
        content.body = body
        content.sound = .default
        let request = UNNotificationRequest(
            identifier: identifier,
            content: content,
            trigger: UNTimeIntervalNotificationTrigger(timeInterval: interval, repeats: false))

        center.add(request) { [weak self] error in
            DispatchQueue.main.async {
                guard let self, error == nil else {
                    completion(false, error?.localizedDescription ?? L10n.text("通知注册失败。", "Failed to schedule notification."))
                    return
                }
                // 若等待系统注册期间用户已取消或发起了更新的提醒，立即回收该过期通知，防止幽灵提醒复活。
                guard self.scheduleRevision == revision else {
                    center.removePendingNotificationRequests(withIdentifiers: [identifier])
                    center.removeDeliveredNotifications(withIdentifiers: [identifier])
                    completion(false, nil)
                    return
                }
                // 新通知注册成功后再移除当前生效的旧通知，避免连续快速调度泄漏中间提醒或失败时误删原提醒。
                if let existing = self.scheduled?.identifier, existing != identifier {
                    center.removePendingNotificationRequests(withIdentifiers: [existing])
                    center.removeDeliveredNotifications(withIdentifiers: [existing])
                }
                let item = Scheduled(identifier: identifier, key: key, title: title, body: body,
                                     fireDate: triggerDate, minutesBefore: safeMinutes,
                                     timeZoneIdentifier: timeZone.identifier)
                self.scheduled = item
                self.persist(item)
                completion(true, nil)
            }
        }
    }

    /// 仅供快照夹具构建「已设置提醒」状态；生产路径无对应环境变量时为空操作。
    func adoptTestScheduled(key: String) {
        guard ProcessInfo.processInfo.environment["FIRESKY_TEST_REMINDER_SCHEDULED"] == "1" else { return }
        scheduleRevision &+= 1
        scheduled = Scheduled(identifier: "firesky.test.scheduled",
                              key: key,
                              title: "FireSky 观测提醒（界面测试）",
                              body: "界面测试提醒，不代表真实通知。",
                              fireDate: Date().addingTimeInterval(30 * 60),
                              minutesBefore: 30,
                              timeZoneIdentifier: "Asia/Shanghai")
    }

    func cancel() {
        scheduleRevision &+= 1
        guard let scheduled else { return }
        center?.removePendingNotificationRequests(withIdentifiers: [scheduled.identifier])
        center?.removeDeliveredNotifications(withIdentifiers: [scheduled.identifier])
        self.scheduled = nil
        defaults.removeObject(forKey: storageKey)
    }

    func openSystemSettings() {
        guard let url = URL(string: "x-apple.systempreferences:com.apple.Notifications-Settings.extension") else { return }
        NSWorkspace.shared.open(url)
    }

    /// 即时投递高分火烧云预警横幅通知（由后台同步完成后的 engine alert_rules 触发）。
    func deliverImmediate(id: String, title: String, body: String) {
        guard let center else { return }
        let safeID = String(id.prefix(96).map { ($0.isWhitespace || $0.isNewline || ":|".contains($0) || $0.unicodeScalars.contains(where: { $0.value < 0x20 || $0.value == 0x7F })) ? "_" : $0 })
        let content = UNMutableNotificationContent()
        content.title = title
        content.body = body
        content.sound = .default
        let request = UNNotificationRequest(
            identifier: "firesky.alert.\(safeID)",
            content: content,
            trigger: nil
        )
        switch permission {
        case .authorized:
            center.add(request) { _ in }
        case .unknown:
            // 冷启动 refreshPermission() 尚未回调时先查询真实授权状态，避免静默丢弃预警。
            center.getNotificationSettings { [weak self] settings in
                let authorized: Bool
                switch settings.authorizationStatus {
                case .authorized, .provisional, .ephemeral:
                    authorized = true
                default:
                    authorized = false
                }
                DispatchQueue.main.async {
                    self?.permission = authorized ? .authorized : (settings.authorizationStatus == .notDetermined ? .notDetermined : .denied)
                    if authorized {
                        center.add(request) { _ in }
                    }
                }
            }
        case .notDetermined, .denied:
            break
        }
    }

    /// 后台同步助手完成/失败通知：由主应用以自身 bundle 身份投递系统横幅，点击可打开 FireSky。
    func deliverSyncNotification(id: String, title: String, body: String) {
        guard let center else { return }
        let safeID = String(id.prefix(96).map { ($0.isWhitespace || $0.isNewline || ":|".contains($0) || $0.unicodeScalars.contains(where: { $0.value < 0x20 || $0.value == 0x7F })) ? "_" : $0 })
        let content = UNMutableNotificationContent()
        content.title = title
        content.body = body
        content.sound = .default
        content.userInfo = ["kind": "sync"]
        let request = UNNotificationRequest(
            identifier: "firesky.sync.\(safeID)",
            content: content,
            trigger: nil
        )
        switch permission {
        case .authorized:
            center.add(request) { _ in }
        case .notDetermined:
            requestAuthorization { granted in
                guard granted else { return }
                center.add(request) { _ in }
            }
        case .unknown:
            // 冷启动 refreshPermission() 尚未回调时主动查询授权，避免同步完成通知被丢弃。
            center.getNotificationSettings { [weak self] settings in
                let resolved: Permission
                switch settings.authorizationStatus {
                case .authorized, .provisional, .ephemeral:
                    resolved = .authorized
                case .notDetermined:
                    resolved = .notDetermined
                case .denied:
                    resolved = .denied
                @unknown default:
                    resolved = .denied
                }
                DispatchQueue.main.async {
                    guard let self else { return }
                    self.permission = resolved
                    if resolved == .authorized {
                        center.add(request) { _ in }
                    } else if resolved == .notDetermined {
                        self.requestAuthorization { granted in
                            guard granted else { return }
                            center.add(request) { _ in }
                        }
                    }
                }
            }
        case .denied:
            break
        }
    }

    private func persist(_ item: Scheduled) {
        guard let data = try? JSONEncoder().encode(item) else { return }
        defaults.set(data, forKey: storageKey)
    }

    private func loadScheduled() {
        guard let center else { return }
        let key = storageKey
        guard let data = defaults.data(forKey: key),
              let item = try? JSONDecoder().decode(Scheduled.self, from: data) else { return }
        center.getPendingNotificationRequests { [weak self] requests in
            let stillPending = requests.contains { $0.identifier == item.identifier }
            DispatchQueue.main.async {
                guard let self else { return }
                // 若异步查询期间用户已新建提醒，不得用旧快照覆盖当前状态或误删持久化数据。
                guard self.scheduled == nil else { return }
                if stillPending {
                    self.scheduled = item
                } else if self.defaults.data(forKey: key) == data {
                    self.defaults.removeObject(forKey: key)
                }
            }
        }
    }
}
