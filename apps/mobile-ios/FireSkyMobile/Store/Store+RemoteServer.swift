import Foundation

extension Store {
    var remoteServerHostLabel: String {
        guard hasSavedRemoteServer,
              let url = URL(string: remoteServerURL),
              let host = url.host,
              !host.isEmpty else {
            return L10n.text("未配置服务器", "No server")
        }
        if let port = url.port {
            return "\(host):\(port)"
        }
        return host
    }

    @discardableResult
    func parsePairingURI(_ raw: String) -> Bool {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty,
              let components = URLComponents(string: trimmed),
              components.scheme?.lowercased() == "firesky",
              (components.host?.lowercased() == "connect"
               || (components.host == nil && components.path.lowercased() == "connect")) else {
            remoteTestOK = false
            remoteTestMessage = L10n.text(
                "配对链接格式无效，应为 firesky://connect?url=...&token=...",
                "Invalid pairing URI; expected firesky://connect?url=...&token=..."
            )
            return false
        }

        let items = components.queryItems ?? []
        let urlValue = items.first(where: { $0.name == "url" })?.value?
            .trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let tokenValue = items.first(where: { $0.name == "token" })?.value?
            .trimmingCharacters(in: .whitespacesAndNewlines) ?? ""

        do {
            let normalized = try RemoteHttpTransport.normalizeBaseURL(urlValue)
            remoteServerURL = normalized.absoluteString
            if tokenValue.isEmpty {
                ServerCredentialStore.deleteToken()
                remoteTokenSaved = false
            }
            remoteTokenDraft = tokenValue
            remoteTestOK = true
            remoteTestMessage = L10n.text(
                "已识别配对信息，正在保存并连接…",
                "Pairing link parsed; saving and connecting…"
            )
            return true
        } catch {
            remoteTestOK = false
            remoteTestMessage = friendlyEngineMessage(error.localizedDescription)
            return false
        }
    }

    /// 处理相机扫描结果：`firesky://connect` 自动保存并连接；纯 `http(s)://` 服务器二维码（如 cloudflared 终端二维码）自动归一化填入地址。
    func applyScannedPairingPayload(_ raw: String) -> Bool {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        let lower = trimmed.lowercased()
        if lower.hasPrefix("https://") || lower.hasPrefix("http://") {
            do {
                let normalized = try RemoteHttpTransport.normalizeBaseURL(trimmed)
                let nextURL = normalized.absoluteString
                if nextURL != remoteServerURL {
                    remoteTokenDraft = ""
                }
                remoteServerURL = nextURL
                remoteTestOK = true
                remoteTestMessage = L10n.text(
                    "已填入服务器地址；如需访问令牌请补充后点击「保存并连接」。",
                    "Server URL filled; enter your access token if required, then tap Save & Connect."
                )
            } catch {
                remoteTestOK = false
                remoteTestMessage = friendlyEngineMessage(error.localizedDescription)
            }
            return false
        }
        return parsePairingURI(trimmed)
    }

    func testRemoteServer() async {
        guard !remoteTesting else { return }
        remoteTesting = true
        remoteTestMessage = ""
        remoteTestOK = false
        defer { remoteTesting = false }

        let draft = remoteTokenDraft.trimmingCharacters(in: .whitespacesAndNewlines)
        let savedURL = UserDefaults.standard.string(forKey: "remoteServerURL") ?? ""
        let normalizedInput = (try? RemoteHttpTransport.normalizeBaseURL(remoteServerURL).absoluteString) ?? ""
        let sameSavedServer = !savedURL.isEmpty && normalizedInput == savedURL
        let effectiveToken = draft.isEmpty ? (sameSavedServer ? (ServerCredentialStore.loadToken() ?? "") : "") : draft
        do {
            let remoteStatus = try await RemoteHttpTransport.testConnection(
                urlString: remoteServerURL,
                token: effectiveToken,
                session: remoteSession
            )
            remoteWorkspace = remoteStatus.workspace
            remoteTestOK = true
            remoteTestMessage = remoteStatus.workspace.isEmpty
                ? L10n.text("连接成功（FireSky 服务在线）。", "Connected (FireSky server online).")
                : L10n.text("连接成功：\(remoteStatus.workspace)", "Connected: \(remoteStatus.workspace)")
        } catch {
            remoteTestOK = false
            remoteTestMessage = friendlyEngineMessage(error.localizedDescription)
        }
    }

    func saveAndConnectRemoteServer() async {
        guard !busy, !probingDownloads, !remoteTesting else { return }
        remoteTesting = true
        remoteTestMessage = ""
        remoteTestOK = false
        defer { remoteTesting = false }

        do {
            let previousURL = UserDefaults.standard.string(forKey: "remoteServerURL") ?? ""
            let normalized = try RemoteHttpTransport.normalizeBaseURL(remoteServerURL)
            remoteServerURL = normalized.absoluteString
            UserDefaults.standard.set(remoteServerURL, forKey: "remoteServerURL")
            hasSavedRemoteServer = true

            let draft = remoteTokenDraft.trimmingCharacters(in: .whitespacesAndNewlines)
            if !draft.isEmpty {
                try ServerCredentialStore.saveToken(draft)
                remoteTokenDraft = ""
                remoteTokenSaved = true
            } else if normalized.absoluteString != previousURL {
                ServerCredentialStore.deleteToken()
                remoteTokenSaved = false
            }

            resetModeSessionState()
            engine.stop()
            status = L10n.text("正在连接远程服务器", "Connecting to remote server")
            await connect(force: true)

            if online {
                remoteTestOK = true
                remoteTestMessage = remoteWorkspace.isEmpty
                    ? L10n.text("已连接到远程服务器。", "Connected to remote server.")
                    : L10n.text("已连接：\(remoteWorkspace)", "Connected: \(remoteWorkspace)")
                await loadInventory()
                loadTaskHistory()
                await refreshCAMSConfiguration()
                await loadRetentionSettings()
                await loadDataSyncSettings()
            } else {
                remoteTestOK = false
                remoteTestMessage = error.isEmpty
                    ? L10n.text("连接远程服务器失败。", "Failed to connect to remote server.")
                    : error
            }
        } catch {
            remoteTestOK = false
            remoteTestMessage = friendlyEngineMessage(error.localizedDescription)
        }
    }

    func clearRemoteToken() {
        ServerCredentialStore.deleteToken()
        remoteTokenDraft = ""
        remoteTokenSaved = false
        remoteTestOK = false
        remoteTestMessage = L10n.text("已清除保存的访问令牌。", "Saved access token cleared.")
    }

    func clearRemoteServerConfiguration() {
        guard !busy, !probingDownloads, !remoteTesting else { return }
        UserDefaults.standard.removeObject(forKey: "remoteServerURL")
        ServerCredentialStore.deleteToken()
        remoteServerURL = ""
        hasSavedRemoteServer = false
        remoteTokenDraft = ""
        remoteTokenSaved = false
        remoteWorkspace = ""
        remoteTestOK = false
        remoteTestMessage = ""
        online = false
        engine.stop()
        resetModeSessionState()
        clearError()
        status = L10n.text("请连接 FireSky 服务器", "Connect to FireSky server")
    }

    func resetModeSessionState() {
        generation = UUID()
        operation?.cancel()
        operation = nil
        publicationTask?.cancel()
        publicationTask = nil
        terrainTask?.cancel()
        terrainTask = nil
        terrainDownloadTask?.cancel()
        terrainDownloadTask = nil
        frozenProfileTask?.cancel()
        frozenProfileTask = nil
        session = nil
        rows = []
        ready = false
        checking = false
        showPreflight = false
        showCycleAgeConfirm = false
        publicationsPending = false
        terrainLoading = false
        terrainDownloading = false
        terrainCancelling = false
        dataSyncAnchor = ""
        result = nil
        resultsByMode.removeAll()
        regionalCache = RegionalForecast(result: nil)
        selectedRegionalCoordinate = nil
        inventory = []
        inventoryCategories = []
        taskHistory = []
        taskHistoryTotal = 0
        taskHistoryRequestID = UUID()
        taskHistoryTask?.cancel()
        taskHistoryTask = nil
        taskHistoryLoaded = false
        taskHistoryLoading = false
        taskHistoryError = ""
        taskHistoryHasMore = false
        taskHistoryCursor = nil
        taskResultCache.removeAll()
        clearTaskSelection()
    }
}
