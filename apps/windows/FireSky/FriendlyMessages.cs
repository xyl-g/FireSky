namespace FireSky;

/// <summary>
/// 引擎锁/让路等机器可读错误串映射为可读双语提示 + 可操作建议，界面不透传裸英文。
/// 仅映射已知的协议级错误；未知错误保留原文以便排查。与 macOS
/// Store.friendlyEngineMessage 保持同一份映射。
/// </summary>
public static class FriendlyMessages
{
    public static string Map(string? message)
    {
        if (message is null) return L10n.T("操作未完成。");
        var text = message.Trim();
        // 锁持有者可能是应用自身的同步轮、后台助手或残留进程；只匹配稳定前缀。
        if (text.StartsWith("another data sync round is active in another process",
                StringComparison.Ordinal))
            return L10n.T("另一轮数据同步正在进行（应用内同步或后台助手），本轮已让路；稍后会自动重试。");
        var mapped = text switch
        {
            "another prepare/forecast is active"
                => L10n.T("已有预测准备或计算正在进行，请等待完成或先取消，再发起本次操作。"),
            "data sync skipped because another prepare/forecast is active"
                => L10n.T("预测准备或计算正在进行，本轮同步已让路；待当前操作完成后再同步。"),
            "another data sync is active" => L10n.T("已有一轮数据同步正在进行，请稍候再试。"),
            "network probe is already active" => L10n.T("网络探测正在进行，请稍候再试。"),
            "desktop operation cancelled" or "nowcast preparation cancelled"
                or "nowcast operation cancelled" => L10n.T("操作已取消。"),
            "nowcast targets more than four hours in the future"
                => L10n.T("实况观测仅支持距朝霞/晚霞时刻 4 小时以内的目标；当前时间距离太远，请在事件前 4 小时内再来，或改用单点/区域预测。"),
            "native nowcast preparation requires two recent HSD frames"
                => L10n.T("实况分析需要最近两帧卫星数据，当前缓存不足；请检查网络后点击「下载缺失数据」重试。"),
            "native nowcast preparation requires a non-fast context"
                => L10n.T("实况准备需要先完成完整预检，请刷新预检后再下载数据。"),
            "nowcast GFS requirements exceed the bounded hour limit"
                => L10n.T("实况所需 GFS 时次超出上限，请刷新预检后重试；若持续出现请更换目标日期。"),
            "HSD preflight frames missing" or "HSD preflight frame time missing"
                => L10n.T("卫星数据预检结果不完整，请刷新预检后重试。"),
            "nowcast cycle is missing" => L10n.T("实况数据周期缺失，请刷新预检后重试。"),
            "native nowcast requires fresh paired motion for a future event"
                => L10n.T("未来时刻的实况分析需要最新成对卫星运动数据，请先点击「下载缺失数据」补齐卫星数据。"),
            "HSD observation precedes GFS prior cycle"
                => L10n.T("卫星观测早于 GFS 先验周期，暂无可用组合；请稍后刷新预检重试。"),
            "data cycle is unverified or older than the latest release; explicit cycle-age confirmation is required"
                => L10n.T("数据周期未核验或不是最新发布，请在确认提示中选择「继续预测」，或先更新数据。"),
            "explicit confirmation is required before forecast"
                => L10n.T("请先在预检窗口确认后再开始预测。"),
            "inputs are missing; prepare data before forecasting"
                => L10n.T("本次预测数据不完整，请先点击「下载缺失数据」补齐。"),
            "strict input integrity check failed"
                => L10n.T("数据完整性校验未通过，请重新下载本次数据后再试。"),
            "assessment main bundle exceeds bounded output size"
                => L10n.T("区域范围或格点密度超出单次输出上限，请缩小区域、降低密度或改用自定义格点后重试。"),
            "Himawari calibrated scan is outside the supported five-minute nowcast window"
                => L10n.T("卫星扫描与目标时刻相差超过 30 分钟，实况窗口尚未开启；请在朝霞/晚霞时刻前半小时再来，或改用单点/区域预测。"),
            "cross-section offset must exactly match the event's five-minute grid"
                => L10n.T("剖面时刻与事件网格不匹配，请重新发起预测；若持续出现请刷新预检后重试。"),
            "native terrain prepass did not produce a final event plan"
                => L10n.T("地形数据预下载未完成，请重试「下载缺失数据」；若持续失败请检查网络后刷新预检。"),
            "unknown regional domain" => L10n.T("所选预测区域无效，请重新选择区域或自定义范围。"),
            "invalid EC data operation/planning limits"
                => L10n.T("EC 数据计划超出规模限制，请缩小预测区域或减少目标日期后重试。"),
            "data sync is not enabled" => L10n.T("后台数据同步未启用，请先在设置中开启。"),
            "native-report-has-no-map-cells" => L10n.T("本次结果未生成地图格网（单点报告不含区域地图）。"),
            _ => null,
        };
        if (mapped is not null) return mapped;
        if (text.StartsWith("data sync source ", StringComparison.Ordinal)
            && text.EndsWith(" is not enabled in settings", StringComparison.Ordinal)
            && text.Length > "data sync source ".Length + " is not enabled in settings".Length)
        {
            var name = text["data sync source ".Length..^" is not enabled in settings".Length].ToUpperInvariant();
            return L10n.IsEnglish
                ? $"Data source {name} is not enabled in Settings; enable it before syncing."
                : $"数据源 {name} 未在设置中启用，请先勾选后再同步。";
        }
        if (text.StartsWith("all model forecasts failed", StringComparison.Ordinal)
            && (text.Contains("wrapped GFS segments overlap", StringComparison.Ordinal)
                || text.Contains("wrapped GFS segments carry different fields", StringComparison.Ordinal)))
            return L10n.T("跨日界线区域的数据段拼接失败，请重新点击「开始预测」重试；若持续出现请刷新预检后重试。");
        if (text.Contains("GEOS-FP HTTP timed out", StringComparison.OrdinalIgnoreCase)
            || (text.Contains("geos-fp", StringComparison.OrdinalIgnoreCase)
                && text.Contains("timed out", StringComparison.OrdinalIgnoreCase)))
            return L10n.T("NASA GEOS-FP 响应超时，请稍后重试、检查代理，或在「设置 → 数据」临时改用 CAMS。");
        if (text.Contains("GEOS-FP HTTP connect error", StringComparison.OrdinalIgnoreCase)
            || text.Contains("GEOS-FP HTTP request error", StringComparison.OrdinalIgnoreCase)
            || text.Contains("GEOS-FP HTTP error", StringComparison.OrdinalIgnoreCase))
            return L10n.T("无法连接 NASA GEOS-FP 服务，请检查网络或代理设置，也可在「设置 → 数据」临时改用 CAMS。");
        if (text.Contains("no published GEOS-FP", StringComparison.OrdinalIgnoreCase)
            || text.Contains("no usable GEOS-FP", StringComparison.OrdinalIgnoreCase))
            return L10n.T("暂未找到可用的 NASA GEOS-FP 预报周期，请稍后重试或临时改用 CAMS。");
        if (text.StartsWith("all model forecasts failed", StringComparison.Ordinal))
            return L10n.T("模型预测失败，请检查数据完整性后重试；若持续出现请刷新预检或缩小预测区域。");
        return message;
    }
}
