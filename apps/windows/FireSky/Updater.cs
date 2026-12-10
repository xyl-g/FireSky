using System.Diagnostics;
using System.Globalization;
using System.IO.Compression;
using System.Net;
using System.Net.Http;
using System.Reflection;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using Microsoft.UI;

namespace FireSky;

/// <summary>
/// 应用内更新（v1.5.0 口径）：GitHub Releases 最新版检查 → 架构匹配的 zip 下载
/// （进度/取消 + SHA256SUMS 校验）→ 解压暂存后由批处理脚本自替换并重启。
/// 检查与下载走 HttpClient（默认系统代理；环境变量代理与 macOS 同口径生效）。
/// 无写权限（如 Program Files 管理员安装）时不静默失败，给出手动安装指引。
/// </summary>
public sealed class Updater
{
    public enum Phase { Idle, Checking, Current, Available, Downloading, Installing, Failed }

    public sealed record Info(
        string Version,
        string Notes,
        string AssetUrl,
        long AssetBytes,
        string? ChecksumUrl);

    public const string Repository = "xyl-g/FireSky";
    private const int MaxRedirects = 5;
    private const int MaxMetadataBytes = 4 * 1024 * 1024;
    private const long MaxArchiveBytes = 512L * 1024 * 1024;
    private const long MaxExtractedBytes = 1024L * 1024 * 1024;
    private const int MaxZipEntries = 65536;

    private Phase phase = Phase.Idle;
    private Info? info;
    private string message = "";
    private long receivedBytes;
    private long totalBytes;
    private double bytesPerSecond;
    private bool autoCheck = true;
    private CancellationTokenSource? checkOperation;
    private CancellationTokenSource? downloadOperation;

    public Phase CurrentPhase => phase;
    public Info? UpdateInfo => info;
    public string Message => message;
    public long ReceivedBytes => receivedBytes;
    public long TotalBytes => totalBytes;
    public double BytesPerSecond => bytesPerSecond;
    public bool AutoCheck => autoCheck;
    public bool IsUpdateAvailable => phase == Phase.Available;

    public event Action? Changed;

    private void Notify() => Changed?.Invoke();

    private static string Bi(string zh, string en) => L10n.IsEnglish ? en : zh;

    public void SetAutoCheck(bool value)
    {
        autoCheck = value;
        Notify();
    }

    // ---------- 纯函数（对齐 macOS Updater / Android AppUpdater） ----------

    /// <summary>"v1.5.0" / "V1.5.0" → "1.5.0"；其余原样返回。</summary>
    public static string NormalizeTag(string tag)
    {
        var trimmed = (tag ?? "").Trim();
        return trimmed.StartsWith("v", StringComparison.OrdinalIgnoreCase) ? trimmed[1..] : trimmed;
    }

    public static bool IsValidVersionToken(string? version)
    {
        if (string.IsNullOrEmpty(version) || version.Length > 32) return false;
        if (version[0] is < '0' or > '9') return false;
        var prevDot = false;
        foreach (var ch in version)
        {
            if (ch == '.')
            {
                if (prevDot) return false;
                prevDot = true;
                continue;
            }
            if (ch is (>= '0' and <= '9') or (>= 'a' and <= 'z') or (>= 'A' and <= 'Z'))
            {
                prevDot = false;
                continue;
            }
            return false;
        }
        return !prevDot;
    }

    /// <summary>资产名匹配：FireSky-{版本}-windows-{架构}.zip。</summary>
    public static string AssetName(string version, string architecture) =>
        $"FireSky-{version}-windows-{architecture}.zip";

    /// <summary>
    /// 语义化版本比较（逐段数值，缺失段按 0，支持 v/V 前缀、-prerelease 与 +build）：
    /// 同核心版本号下，正式版严格高于预发布版（如 2.0.3 &gt; 2.0.3-rc.1）。
    /// </summary>
    public static int CompareVersions(string left, string right)
    {
        var (leftCore, leftPre) = SplitSemVer(left);
        var (rightCore, rightPre) = SplitSemVer(right);
        var count = Math.Max(leftCore.Count, rightCore.Count);
        for (var i = 0; i < count; i++)
        {
            var l = i < leftCore.Count ? leftCore[i] : 0;
            var r = i < rightCore.Count ? rightCore[i] : 0;
            if (l < r) return -1;
            if (l > r) return 1;
        }
        if (leftPre == null && rightPre == null) return 0;
        if (leftPre == null) return 1;
        if (rightPre == null) return -1;

        var leftIds = leftPre.Split('.');
        var rightIds = rightPre.Split('.');
        var minIds = Math.Min(leftIds.Length, rightIds.Length);
        for (var i = 0; i < minIds; i++)
        {
            var a = leftIds[i];
            var b = rightIds[i];
            if (string.Equals(a, b, StringComparison.Ordinal)) continue;
            var aIsNum = long.TryParse(a, NumberStyles.None, CultureInfo.InvariantCulture, out var aNum);
            var bIsNum = long.TryParse(b, NumberStyles.None, CultureInfo.InvariantCulture, out var bNum);
            if (aIsNum && bIsNum) return aNum.CompareTo(bNum);
            if (aIsNum) return -1;
            if (bIsNum) return 1;
            return Math.Sign(string.CompareOrdinal(a, b));
        }
        return leftIds.Length.CompareTo(rightIds.Length);
    }

    private static (List<int> Core, string? Prerelease) SplitSemVer(string raw)
    {
        var withoutBuild = NormalizeTag(raw);
        var plusIdx = withoutBuild.IndexOf('+');
        if (plusIdx >= 0) withoutBuild = withoutBuild[..plusIdx];
        withoutBuild = withoutBuild.Trim();
        if (withoutBuild.Length == 0) return ([], null);
        var dashIdx = withoutBuild.IndexOf('-');
        var coreText = dashIdx >= 0 ? withoutBuild[..dashIdx] : withoutBuild;
        var prerelease = dashIdx >= 0 && dashIdx + 1 < withoutBuild.Length
            ? withoutBuild[(dashIdx + 1)..]
            : null;
        var segments = coreText.Length == 0
            ? []
            : coreText.Split('.', StringSplitOptions.RemoveEmptyEntries)
                .Select(part => int.TryParse(part, NumberStyles.None, CultureInfo.InvariantCulture, out var n) ? n : 0)
                .ToList();
        return (segments, prerelease);
    }

    public static bool IsTrustedGitHubHost(string? host)
    {
        if (string.IsNullOrWhiteSpace(host)) return false;
        var lower = host.Trim().ToLowerInvariant();
        return lower == "github.com"
            || lower.EndsWith(".github.com", StringComparison.Ordinal)
            || lower == "githubusercontent.com"
            || lower.EndsWith(".githubusercontent.com", StringComparison.Ordinal);
    }

    public static bool IsTrustedGitHubHttpsUri(Uri? uri) =>
        uri != null
        && uri.IsAbsoluteUri
        && string.Equals(uri.Scheme, Uri.UriSchemeHttps, StringComparison.OrdinalIgnoreCase)
        && uri.IsDefaultPort
        && string.IsNullOrEmpty(uri.UserInfo)
        && string.IsNullOrEmpty(uri.Fragment)
        && IsTrustedGitHubHost(uri.Host);

    public static bool IsTrustedGitHubHttpsUrl(string? raw) =>
        !string.IsNullOrWhiteSpace(raw)
        && Uri.TryCreate(raw, UriKind.Absolute, out var uri)
        && IsTrustedGitHubHttpsUri(uri);

    public static bool IsTrustedReleaseAssetUrl(string? raw)
    {
        if (string.IsNullOrWhiteSpace(raw)
            || raw.IndexOf("..", StringComparison.Ordinal) >= 0
            || !Uri.TryCreate(raw, UriKind.Absolute, out var uri)
            || !uri.IsAbsoluteUri
            || !string.Equals(uri.Scheme, Uri.UriSchemeHttps, StringComparison.OrdinalIgnoreCase)
            || !string.Equals(uri.Host, "github.com", StringComparison.OrdinalIgnoreCase)
            || !uri.IsDefaultPort
            || !string.IsNullOrEmpty(uri.UserInfo)
            || !string.IsNullOrEmpty(uri.Fragment))
            return false;

        foreach (var seg in uri.AbsolutePath.Split('/', StringSplitOptions.RemoveEmptyEntries))
        {
            var unescaped = Uri.UnescapeDataString(seg);
            if (unescaped == ".." || unescaped == ".") return false;
        }
        var expectedPrefix = $"/{Repository}/releases/download/";
        return uri.AbsolutePath.StartsWith(expectedPrefix, StringComparison.OrdinalIgnoreCase)
            && uri.AbsolutePath.Length > expectedPrefix.Length;
    }

    /// <summary>当前机器架构（x64 / arm64），与发布资产命名一致。</summary>
    public static string MachineArchitecture() =>
        System.Runtime.InteropServices.RuntimeInformation.ProcessArchitecture
            == System.Runtime.InteropServices.Architecture.Arm64 ? "arm64" : "x64";

    /// <summary>当前应用版本（来自程序集 Version，构建时注入 engine/Cargo.toml 版本）。</summary>
    public static string CurrentVersion()
    {
        var version = Assembly.GetEntryAssembly()?.GetName().Version;
        return version == null ? "" : $"{version.Major}.{version.Minor}.{version.Build}";
    }

    /// <summary>从 release JSON 解析更新信息（架构匹配 zip 资产 + SHA256SUMS.txt 地址，均限受信任 HTTPS 主机）。</summary>
    public static Info? ParseRelease(JsonObject? release, string architecture)
    {
        if (release == null) return null;
        if (BoolOf(release["draft"]) || BoolOf(release["prerelease"])) return null;
        var version = NormalizeTag(TextOf(release["tag_name"]));
        if (!IsValidVersionToken(version)) return null;
        var wanted = AssetName(version, architecture);
        string? assetUrl = null;
        long assetBytes = 0;
        string? checksumUrl = null;
        foreach (var asset in release["assets"] as JsonArray ?? [])
        {
            if (asset is not JsonObject item) continue;
            var name = TextOf(item["name"]);
            var url = TextOf(item["browser_download_url"]);
            if (name == wanted && IsTrustedReleaseAssetUrl(url))
            {
                assetUrl = url;
                var rawSize = (long?)DoubleOf(item["size"]) ?? 0;
                assetBytes = Math.Max(0, rawSize);
            }
            if (name == "SHA256SUMS.txt" && url.Length > 0)
            {
                if (!IsTrustedReleaseAssetUrl(url)) return null;
                checksumUrl = url;
            }
        }
        if (assetUrl == null) return null;
        var body = TextOf(release["body"]);
        return new Info(version, body.Length > 1200 ? body[..1200] : body,
            assetUrl, assetBytes, checksumUrl);
    }

    /// <summary>SHA256SUMS.txt 中本架构资产的校验和行；缺失返回 null。</summary>
    public static string? ChecksumRow(string checksumsText, string assetName)
    {
        foreach (var rawLine in checksumsText.Split('\n'))
        {
            var line = rawLine.Trim();
            if (line.Length == 0) continue;
            var parts = line.Split([' ', '\t'], 2, StringSplitOptions.RemoveEmptyEntries);
            if (parts.Length < 2) continue;
            if (!IsHex64(parts[0])) continue;
            var rawName = parts[1].Trim().TrimStart('*').Replace('\\', '/');
            var lastSlash = rawName.LastIndexOf('/');
            var fileName = lastSlash >= 0 ? rawName[(lastSlash + 1)..] : rawName;
            if (string.Equals(fileName, assetName, StringComparison.Ordinal))
                return parts[0].ToLowerInvariant();
        }
        return null;
    }

    private static bool BoolOf(JsonNode? node) =>
        node is JsonValue value && value.TryGetValue<bool>(out var flag) && flag;

    private static string TextOf(JsonNode? node) =>
        node is JsonValue value
        && value.GetValueKind() == JsonValueKind.String
        && value.TryGetValue<string>(out var text)
            ? text
            : "";

    private static double? DoubleOf(JsonNode? node) =>
        node is JsonValue value
        && value.GetValueKind() == JsonValueKind.Number
        && value.TryGetValue<double>(out var number)
        && double.IsFinite(number)
            ? number
            : null;

    private static bool IsHex64(string value) =>
        value.Length == 64 && value.All(Uri.IsHexDigit);

    // ---------- 会话（系统代理 + 环境代理 + 受控 HTTPS 重定向校验） ----------

    private static HttpClient MakeClient(int timeoutSeconds)
    {
        var handler = new HttpClientHandler
        {
            UseProxy = true,
            DefaultProxyCredentials = CredentialCache.DefaultCredentials,
            AutomaticDecompression = DecompressionMethods.None,
            AllowAutoRedirect = false,
        };
        // 仅在环境变量显式配置代理时覆盖；未配置时不赋值 null，避免关闭 Windows 系统代理（WinINET/PAC）。
        if (EnvironmentProxy() is { } envProxy)
        {
            handler.Proxy = envProxy;
        }
        var client = new HttpClient(handler) { Timeout = TimeSpan.FromSeconds(timeoutSeconds) };
        var version = CurrentVersion();
        client.DefaultRequestHeaders.UserAgent.ParseAdd(
            $"FireSky/{(string.IsNullOrEmpty(version) ? "dev" : version)} (Windows)");
        return client;
    }

    private static async Task<(HttpResponseMessage Response, Uri FinalUri)> SendFollowingTrustedRedirectsAsync(
        HttpClient client,
        string initialUrl,
        string? acceptHeader,
        CancellationToken token)
    {
        if (!IsTrustedGitHubHttpsUrl(initialUrl))
            throw new UpdateException(Bi("拒绝不受信任或非 HTTPS 的更新地址", "Refused untrusted or non-HTTPS update URL"));

        var current = new Uri(initialUrl);
        for (var hop = 0; hop <= MaxRedirects; hop++)
        {
            using var request = new HttpRequestMessage(HttpMethod.Get, current);
            if (!string.IsNullOrEmpty(acceptHeader))
                request.Headers.Accept.ParseAdd(acceptHeader);
            var response = await client.SendAsync(request, HttpCompletionOption.ResponseHeadersRead, token);
            var code = (int)response.StatusCode;
            if (code is 301 or 302 or 303 or 307 or 308)
            {
                var location = response.Headers.Location;
                response.Dispose();
                if (location == null)
                    throw new UpdateException(Bi("更新重定向缺少目标地址", "Update redirect is missing a Location header"));
                var next = location.IsAbsoluteUri ? location : new Uri(current, location);
                if (!IsTrustedGitHubHttpsUri(next))
                    throw new UpdateException(Bi($"拒绝重定向至不受信任的地址：{next.Host}", $"Refused redirect to untrusted host: {next.Host}"));
                current = next;
                continue;
            }
            return (response, current);
        }
        throw new UpdateException(Bi("更新重定向次数过多", "Too many update redirects"));
    }

    private static async Task<string> ReadBoundedStringAsync(
        HttpContent content,
        int maxBytes,
        CancellationToken token)
    {
        if (content.Headers.ContentLength is { } contentLength && contentLength > maxBytes)
            throw new UpdateException(Bi("更新元数据响应超出大小上限", "Update metadata response exceeds size limit"));

        await using var stream = await content.ReadAsStreamAsync(token);
        using var memory = new MemoryStream();
        var buffer = new byte[16 * 1024];
        var total = 0;
        while (true)
        {
            var read = await stream.ReadAsync(buffer, token);
            if (read == 0) break;
            total += read;
            if (total > maxBytes)
                throw new UpdateException(Bi("更新元数据响应超出大小上限", "Update metadata response exceeds size limit"));
            memory.Write(buffer, 0, read);
        }
        return Encoding.UTF8.GetString(memory.ToArray());
    }

    private static IWebProxy? EnvironmentProxy()
    {
        var environment = Environment.GetEnvironmentVariables();
        var raw = (environment["https_proxy"] ?? environment["HTTPS_PROXY"]
            ?? environment["all_proxy"] ?? environment["ALL_PROXY"]) as string;
        var proxy = raw?.Trim();
        if (string.IsNullOrWhiteSpace(proxy)) return null;
        try
        {
            if (!proxy.Contains("://", StringComparison.Ordinal)) proxy = $"http://{proxy}";
            return new WebProxy(new Uri(proxy));
        }
        catch (UriFormatException) { return null; }
    }

    public void OpenDownloadInBrowser()
    {
        var fallback = $"https://github.com/{Repository}/releases/latest";
        var candidate = info?.AssetUrl;
        var url = IsTrustedReleaseAssetUrl(candidate) ? candidate! : fallback;
        try
        {
            Process.Start(new ProcessStartInfo(url) { UseShellExecute = true });
        }
        catch (Exception error)
        {
            message = FriendlyUpdateError(error);
            Notify();
        }
    }

    private sealed class UpdateException(string message) : Exception(message);

    // ---------- 检查 ----------

    public async void CheckForUpdates(bool interactive)
    {
        if (phase is Phase.Checking or Phase.Downloading or Phase.Installing) return;
        checkOperation?.Cancel();
        checkOperation?.Dispose();
        checkOperation = new CancellationTokenSource();
        var token = checkOperation.Token;
        phase = Phase.Checking;
        message = "";
        Notify();
        try
        {
            var found = await FetchLatestRelease(token);
            if (found == null)
            {
                phase = Phase.Current;
                message = Bi($"已是最新版本（{CurrentVersion()}）。", $"Up to date ({CurrentVersion()}).");
            }
            else
            {
                info = found;
                phase = Phase.Available;
                message = "";
            }
        }
        catch (OperationCanceledException) when (token.IsCancellationRequested)
        {
            phase = Phase.Idle;
        }
        catch (Exception error)
        {
            info = null;
            // 静默检查失败不打扰；手动检查给出具体原因。
            message = interactive ? FriendlyUpdateError(error) : "";
            phase = interactive ? Phase.Failed : Phase.Idle;
        }
        Notify();
    }

    private async Task<Info?> FetchLatestRelease(CancellationToken token)
    {
        using var client = MakeClient(20);
        var (response, _) = await SendFollowingTrustedRedirectsAsync(
            client,
            $"https://api.github.com/repos/{Repository}/releases/latest",
            "application/vnd.github+json",
            token);
        using (response)
        {
            if (response.StatusCode is HttpStatusCode.Forbidden or HttpStatusCode.TooManyRequests)
            {
                return await FetchLatestReleaseFallback(token);
            }
            if (response.StatusCode != HttpStatusCode.OK)
                throw new UpdateException(Bi($"GitHub 返回状态 {(int)response.StatusCode}", $"GitHub returned HTTP {(int)response.StatusCode}"));
            var text = await ReadBoundedStringAsync(response.Content, MaxMetadataBytes, token);
            var release = JsonNode.Parse(text) as JsonObject
                ?? throw new UpdateException(L10n.T("GitHub 响应无法解析"));
            var architecture = MachineArchitecture();
            var parsed = ParseRelease(release, architecture)
                ?? throw new UpdateException(Bi($"最新 Release 没有适用于 {architecture} 的安装包", $"Latest release has no {architecture} installer package"));
            if (CompareVersions(parsed.Version, CurrentVersion()) <= 0) return null;
            return parsed;
        }
    }

    private async Task<Info?> FetchLatestReleaseFallback(CancellationToken token)
    {
        using var client = MakeClient(20);
        var (response, finalUri) = await SendFollowingTrustedRedirectsAsync(
            client,
            $"https://github.com/{Repository}/releases/latest",
            null,
            token);
        using (response)
        {
            if (response.StatusCode != HttpStatusCode.OK)
                throw new UpdateException(Bi($"GitHub Releases 页面返回状态 {(int)response.StatusCode}", $"GitHub Releases page returned HTTP {(int)response.StatusCode}"));
            if (!finalUri.AbsolutePath.Contains("/releases/tag/", StringComparison.Ordinal))
                throw new UpdateException(L10n.T("未在 GitHub Releases 页面找到有效版本标签"));
            var tag = finalUri.AbsolutePath.Split('/', StringSplitOptions.RemoveEmptyEntries).LastOrDefault() ?? "";
            var version = NormalizeTag(tag);
            if (!IsValidVersionToken(version))
                throw new UpdateException(Bi($"GitHub Releases 标签格式无效：{tag}", $"Invalid GitHub release tag: {tag}"));
            if (CompareVersions(version, CurrentVersion()) <= 0) return null;
            var architecture = MachineArchitecture();
            var assetName = AssetName(version, architecture);
            var assetUrl = $"https://github.com/{Repository}/releases/download/{tag}/{assetName}";
            var checksumUrl = $"https://github.com/{Repository}/releases/download/{tag}/SHA256SUMS.txt";
            var notes = L10n.IsEnglish
                ? $"Detected v{version} via Releases redirect fallback because GitHub API was rate-limited (403/429). Detailed release notes are unavailable here; check the GitHub Releases page."
                : $"由于 GitHub API 请求受限（403/429），本次通过 Releases 页面重定向回退检测到 v{version}，未获取详细更新日志；请前往 GitHub Releases 页面查看完整说明。";
            return new Info(version, notes, assetUrl, 0, checksumUrl);
        }
    }

    // ---------- 下载 + 校验 + 安装 ----------

    private static string CreateIsolatedUpdateRunDirectory(string version)
    {
        var cleanVersion = NormalizeTag(version);
        if (!IsValidVersionToken(cleanVersion))
            throw new UpdateException(Bi("安装包版本号格式无效", "Invalid update version string"));
        var localAppData = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
        var baseRoot = string.IsNullOrWhiteSpace(localAppData)
            ? Path.Combine(Path.GetTempPath(), "FireSky-PrivateUpdates")
            : Path.Combine(localAppData, "FireSky", "Updates");
        Directory.CreateDirectory(baseRoot);
        if ((File.GetAttributes(baseRoot) & FileAttributes.ReparsePoint) != 0)
            throw new UpdateException(Bi("更新工作目录不能为符号链接或重解析点", "Update staging directory must not be a symlink or reparse point"));

        // Clean up stale run-* directories older than 24 hours on a best-effort basis.
        try
        {
            foreach (var dir in Directory.GetDirectories(baseRoot, "run-*"))
            {
                if ((File.GetAttributes(dir) & FileAttributes.ReparsePoint) != 0) continue;
                if (DateTime.UtcNow - Directory.GetCreationTimeUtc(dir) > TimeSpan.FromHours(24))
                    Directory.Delete(dir, recursive: true);
            }
        }
        catch { }

        var runDir = Path.Combine(baseRoot, $"run-{cleanVersion}-{Guid.NewGuid():N}");
        Directory.CreateDirectory(runDir);
        return runDir;
    }

    public async void DownloadAndInstall()
    {
        if (info == null || phase != Phase.Available) return;
        var target = info;
        phase = Phase.Downloading;
        receivedBytes = 0;
        totalBytes = target.AssetBytes;
        bytesPerSecond = 0;
        message = "";
        Notify();
        downloadOperation?.Cancel();
        downloadOperation?.Dispose();
        downloadOperation = new CancellationTokenSource();
        var token = downloadOperation.Token;
        string? runDir = null;
        var launchedInstaller = false;
        try
        {
            runDir = CreateIsolatedUpdateRunDirectory(target.Version);
            var archive = await DownloadZip(target, runDir, token);
            await VerifyChecksum(target, archive, token);
            bytesPerSecond = 0;
            phase = Phase.Installing;
            Notify();
            await InstallArchive(runDir, archive);
            launchedInstaller = true;
            // InstallArchive 成功后进程已被批处理重启流程接管；这里等待退出。
            await Task.Delay(1500, CancellationToken.None);
            Environment.Exit(0);
        }
        catch (OperationCanceledException) when (token.IsCancellationRequested)
        {
            bytesPerSecond = 0;
            phase = Phase.Available;
            message = L10n.T("已取消下载；未安装任何内容。");
            Notify();
        }
        catch (Exception error)
        {
            bytesPerSecond = 0;
            phase = Phase.Failed;
            message = FriendlyUpdateError(error);
            Notify();
        }
        finally
        {
            if (!launchedInstaller && runDir != null)
            {
                try { if (Directory.Exists(runDir)) Directory.Delete(runDir, recursive: true); }
                catch { }
            }
        }
    }

    public void CancelDownload()
    {
        if (phase != Phase.Downloading) return;
        downloadOperation?.Cancel();
    }

    /// <summary>流式下载 zip 到用户私有暂存目录，按 1 MiB 落盘并强刷磁盘后返回。</summary>
    private async Task<string> DownloadZip(Info target, string runDir, CancellationToken token)
    {
        using var client = MakeClient(600);
        var (response, _) = await SendFollowingTrustedRedirectsAsync(
            client, target.AssetUrl, "application/octet-stream", token);
        using (response)
        {
            if (response.StatusCode != HttpStatusCode.OK)
                throw new UpdateException(Bi($"下载失败：GitHub 返回状态 {(int)response.StatusCode}", $"Download failed: HTTP {(int)response.StatusCode}"));
            if (response.Content.Headers.ContentLength is { } length && length > 0)
                totalBytes = length;
            if (totalBytes > MaxArchiveBytes)
                throw new UpdateException(Bi("安装包体积超出安全上限", "Installer archive exceeds maximum allowed size"));
            Notify();

            var archive = Path.Combine(runDir, AssetName(NormalizeTag(target.Version), MachineArchitecture()));
            try
            {
                await using (var stream = await response.Content.ReadAsStreamAsync(token))
                await using (var output = new FileStream(archive, FileMode.CreateNew, FileAccess.Write, FileShare.None,
                    bufferSize: 1 << 20, FileOptions.Asynchronous | FileOptions.SequentialScan))
                {
                    var buffer = new byte[1 << 20];
                    var sw = Stopwatch.StartNew();
                    long lastNotifyMs = 0;
                    long lastNotifyBytes = 0;
                    while (true)
                    {
                        token.ThrowIfCancellationRequested();
                        var read = await stream.ReadAsync(buffer, token);
                        if (read == 0) break;
                        receivedBytes += read;
                        if (receivedBytes > MaxArchiveBytes)
                            throw new UpdateException(Bi("安装包体积超出安全上限", "Installer archive exceeds maximum allowed size"));
                        await output.WriteAsync(buffer.AsMemory(0, read), token);
                        var elapsedMs = sw.ElapsedMilliseconds - lastNotifyMs;
                        if (elapsedMs >= 200)
                        {
                            var instant = (receivedBytes - lastNotifyBytes) / (elapsedMs / 1000.0);
                            bytesPerSecond = bytesPerSecond > 0 ? (0.3 * instant + 0.7 * bytesPerSecond) : instant;
                            lastNotifyMs = sw.ElapsedMilliseconds;
                            lastNotifyBytes = receivedBytes;
                            Notify();
                        }
                    }
                    output.Flush(flushToDisk: true);
                }
                if (receivedBytes <= 0)
                    throw new UpdateException(Bi("下载的安装包为空", "Downloaded installer archive is empty"));
                Notify();
                if (totalBytes > 0 && receivedBytes != totalBytes)
                {
                    throw new UpdateException(Bi($"下载不完整（{receivedBytes}/{totalBytes} 字节）", $"Incomplete download ({receivedBytes}/{totalBytes} bytes)"));
                }
                return archive;
            }
            catch
            {
                try { if (File.Exists(archive)) File.Delete(archive); }
                catch { }
                throw;
            }
        }
    }

    /// <summary>SHA256SUMS.txt 校验（强制 fail-closed，缺失或校验失败均放弃安装）。</summary>
    private async Task VerifyChecksum(Info target, string archive, CancellationToken token)
    {
        if (string.IsNullOrWhiteSpace(target.ChecksumUrl) || !IsTrustedReleaseAssetUrl(target.ChecksumUrl))
        {
            try { if (File.Exists(archive)) File.Delete(archive); } catch { }
            throw new UpdateException(L10n.T("该版本缺少 SHA256SUMS.txt 校验文件，已放弃安装"));
        }
        try
        {
            using var client = MakeClient(30);
            var (response, _) = await SendFollowingTrustedRedirectsAsync(client, target.ChecksumUrl, null, token);
            using (response)
            {
                if (response.StatusCode != HttpStatusCode.OK)
                    throw new UpdateException(L10n.T("无法获取 SHA256SUMS.txt 进行校验"));
                var text = await ReadBoundedStringAsync(response.Content, MaxMetadataBytes, token);
                var expected = ChecksumRow(text, AssetName(NormalizeTag(target.Version), MachineArchitecture()))
                    ?? throw new UpdateException(L10n.T("SHA256SUMS.txt 中没有本架构安装包的校验和"));
                var actual = await Task.Run(() => Sha256OfFile(archive), token);
                if (actual != expected)
                    throw new UpdateException(L10n.T("SHA256 校验不匹配，已放弃安装"));
            }
        }
        catch
        {
            try { if (File.Exists(archive)) File.Delete(archive); } catch { }
            throw;
        }
    }

    internal static string Sha256OfFile(string path)
    {
        if ((File.GetAttributes(path) & FileAttributes.ReparsePoint) != 0)
            throw new UpdateException(Bi("拒绝校验符号链接文件", "Refusing to hash a symbolic link"));
        using var stream = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read);
        return Convert.ToHexString(SHA256.HashData(stream)).ToLowerInvariant();
    }

    private static void ExtractArchiveSafely(string archivePath, string stageDirectory)
    {
        Directory.CreateDirectory(stageDirectory);
        var stageFull = Path.GetFullPath(stageDirectory);
        var stagePrefix = stageFull.EndsWith(Path.DirectorySeparatorChar)
            ? stageFull
            : stageFull + Path.DirectorySeparatorChar;

        using var zip = ZipFile.OpenRead(archivePath);
        if (zip.Entries.Count == 0 || zip.Entries.Count > MaxZipEntries)
            throw new UpdateException(Bi("安装包条目数量异常", "Installer archive has an invalid entry count"));

        long totalExtracted = 0;
        var buffer = new byte[64 * 1024];
        foreach (var entry in zip.Entries)
        {
            if (string.IsNullOrEmpty(entry.FullName)) continue;
            // Reject Unix symlinks (S_IFLNK = 0120000) or Windows reparse points encoded in Zip attributes.
            var unixFileType = (entry.ExternalAttributes >> 16) & 0xF000;
            var winAttrs = (FileAttributes)(entry.ExternalAttributes & 0xFFFF);
            if (unixFileType == 0xA000 || (winAttrs & FileAttributes.ReparsePoint) != 0)
                throw new UpdateException(Bi("安装包包含不允许的符号链接条目", "Installer archive contains disallowed symbolic link entries"));

            if (entry.FullName.IndexOf(':') >= 0
                || entry.FullName.IndexOf('\0') >= 0)
                throw new UpdateException(Bi("安装包包含不允许的路径字符", "Installer archive contains disallowed path characters"));

            var relative = entry.FullName.Replace('/', Path.DirectorySeparatorChar);
            var destination = Path.GetFullPath(Path.Combine(stageFull, relative));
            if (!destination.StartsWith(stagePrefix, StringComparison.OrdinalIgnoreCase))
                throw new UpdateException(Bi("安装包包含越界路径条目（Zip-Slip）", "Installer archive contains an out-of-bounds path (Zip-Slip)"));

            if (entry.FullName.EndsWith('/') || entry.FullName.EndsWith('\\'))
            {
                Directory.CreateDirectory(destination);
                continue;
            }

            var parentDir = Path.GetDirectoryName(destination);
            if (string.IsNullOrEmpty(parentDir) || (!string.Equals(parentDir, stageFull, StringComparison.OrdinalIgnoreCase)
                && !parentDir.StartsWith(stagePrefix, StringComparison.OrdinalIgnoreCase)))
            {
                throw new UpdateException(Bi("安装包父目录路径越界", "Installer archive parent directory is out of bounds"));
            }
            Directory.CreateDirectory(parentDir);

            using var entryStream = entry.Open();
            using var outStream = new FileStream(destination, FileMode.CreateNew, FileAccess.Write, FileShare.None);
            while (true)
            {
                var read = entryStream.Read(buffer, 0, buffer.Length);
                if (read == 0) break;
                totalExtracted += read;
                if (totalExtracted > MaxExtractedBytes)
                    throw new UpdateException(Bi("安装包解压体积超出安全上限", "Extracted installer size exceeds safety limit"));
                outStream.Write(buffer, 0, read);
            }
            outStream.Flush(flushToDisk: true);
        }
    }

    /// <summary>解压到私有暂存目录 → 校验 FireSky.exe → 通过环境变量向批处理传参执行自替换并重启。</summary>
    private static async Task InstallArchive(string runDir, string archive)
    {
        await Task.Run(() =>
        {
            var appDirectory = AppContext.BaseDirectory.TrimEnd(Path.DirectorySeparatorChar, Path.AltDirectorySeparatorChar);
            var parentDirectory = Path.GetDirectoryName(appDirectory);
            if (string.IsNullOrWhiteSpace(parentDirectory))
            {
                throw new UpdateException(Bi(
                    "当前运行在磁盘根目录，不支持自动替换；请手动解压更新包。",
                    "Cannot self-update from a drive root directory; please extract the zip manually."));
            }
            // 写权限探测：自替换需要同时写当前目录及其父目录（move 备份旧目录）。
            try
            {
                var probe = Path.Combine(appDirectory, $".update-probe-{Guid.NewGuid():N}");
                using (File.Create(probe)) { }
                File.Delete(probe);
                var parentProbe = Path.Combine(parentDirectory, $".firesky-update-probe-{Guid.NewGuid():N}");
                using (File.Create(parentProbe)) { }
                File.Delete(parentProbe);
            }
            catch (Exception error)
            {
                throw new UpdateException(Bi(
                    $"安装目录或其上级目录没有写权限（{error.Message}）。请到 GitHub Releases 手动下载安装器或 zip 安装。",
                    $"Installation directory or its parent is not writable ({error.Message}). Download the installer or zip manually from GitHub Releases."));
            }

            var stage = Path.Combine(runDir, "staged");
            ExtractArchiveSafely(archive, stage);
            var stagedAppDir = Path.Combine(stage, "FireSky");
            var stagedExe = Path.Combine(stagedAppDir, "FireSky.exe");
            if (!File.Exists(stagedExe))
                throw new UpdateException(L10n.T("安装包内未找到 FireSky\\FireSky.exe"));

            var backup = $"{appDirectory}.old-{DateTime.UtcNow:yyyyMMddHHmmss}";
            var pid = Environment.ProcessId;
            var script = Path.Combine(runDir, "apply.cmd");
            // All dynamic paths are passed via ProcessStartInfo.Environment so special
            // characters (&, %, parentheses) in user folder names cannot break or inject cmd.exe.
            const string content = """
                @echo off
                setlocal EnableExtensions DisableDelayedExpansion
                chcp 65001 >nul
                set /a tries=0
                :wait
                tasklist /FI "PID eq %FIRESKY_UPD_PID%" /FO CSV /NH 2>nul | find ",""%FIRESKY_UPD_PID%""," >nul
                if not errorlevel 1 (
                    set /a tries+=1
                    if %tries% GEQ 60 goto abort
                    ping 127.0.0.1 -n 2 >nul
                    goto wait
                )
                if exist "%FIRESKY_UPD_APP%" (
                    move /y "%FIRESKY_UPD_APP%" "%FIRESKY_UPD_BACKUP%" >nul
                    if errorlevel 1 goto abort
                )
                robocopy "%FIRESKY_UPD_STAGE_APP%" "%FIRESKY_UPD_APP%" /E /NFL /NDL /NJH /NJS /NC /NS /NP >nul
                if errorlevel 8 goto rollback
                if not exist "%FIRESKY_UPD_APP%\FireSky.exe" goto rollback
                if exist "%FIRESKY_UPD_BACKUP%" rd /s /q "%FIRESKY_UPD_BACKUP%"
                if exist "%FIRESKY_UPD_STAGE_ROOT%" rd /s /q "%FIRESKY_UPD_STAGE_ROOT%"
                if exist "%FIRESKY_UPD_ARCHIVE%" del /f /q "%FIRESKY_UPD_ARCHIVE%"
                start "" "%FIRESKY_UPD_APP%\FireSky.exe"
                del "%~f0"
                exit /b 0
                :rollback
                if exist "%FIRESKY_UPD_BACKUP%" (
                    if exist "%FIRESKY_UPD_APP%" rd /s /q "%FIRESKY_UPD_APP%"
                    move /y "%FIRESKY_UPD_BACKUP%" "%FIRESKY_UPD_APP%" >nul
                )
                :abort
                if exist "%FIRESKY_UPD_STAGE_ROOT%" rd /s /q "%FIRESKY_UPD_STAGE_ROOT%"
                if exist "%FIRESKY_UPD_ARCHIVE%" del /f /q "%FIRESKY_UPD_ARCHIVE%"
                start "" "%FIRESKY_UPD_APP%\FireSky.exe"
                del "%~f0"
                exit /b 1
                """;
            File.WriteAllText(script, content, new UTF8Encoding(encoderShouldEmitUTF8Identifier: false));
            var cmdExe = Path.Combine(Environment.SystemDirectory, "cmd.exe");
            var startInfo = new ProcessStartInfo(cmdExe)
            {
                Arguments = "/d /c \"\"%FIRESKY_UPD_SCRIPT%\"\"",
                WorkingDirectory = Path.GetTempPath(),
                UseShellExecute = false,
                CreateNoWindow = true,
            };
            startInfo.Environment["FIRESKY_UPD_SCRIPT"] = script;
            startInfo.Environment["FIRESKY_UPD_PID"] = pid.ToString(CultureInfo.InvariantCulture);
            startInfo.Environment["FIRESKY_UPD_APP"] = appDirectory;
            startInfo.Environment["FIRESKY_UPD_BACKUP"] = backup;
            startInfo.Environment["FIRESKY_UPD_STAGE_ROOT"] = stage;
            startInfo.Environment["FIRESKY_UPD_STAGE_APP"] = stagedAppDir;
            startInfo.Environment["FIRESKY_UPD_ARCHIVE"] = archive;
            if (Process.Start(startInfo) == null)
                throw new UpdateException(Bi("无法启动更新应用脚本", "Failed to launch update installer script"));
        });
    }

    private static string FriendlyUpdateError(Exception error)
    {
        if (error is UpdateException specific)
        {
            var detail = specific.Message;
            return detail.Contains(L10n.T("校验和"), StringComparison.Ordinal)
                || detail.Contains("SHA256", StringComparison.OrdinalIgnoreCase)
                || detail.Contains(L10n.T("权限"), StringComparison.Ordinal)
                || detail.Contains("writable", StringComparison.OrdinalIgnoreCase)
                    ? detail
                    : Bi($"更新检查/下载失败：{detail}", $"Update check/download failed: {detail}");
        }
        var lower = error.Message.ToLowerInvariant();
        if (lower.Contains("timeout") || lower.Contains("timed out")
            || lower.Contains("connection") || lower.Contains("network")
            || lower.Contains("socket"))
        {
            return Bi(
                $"无法连接 GitHub（检查网络或代理设置）。{error.Message}",
                $"Cannot reach GitHub (check your network or proxy settings). {error.Message}");
        }
        return Bi($"更新检查/下载失败：{error.Message}", $"Update check/download failed: {error.Message}");
    }
}
