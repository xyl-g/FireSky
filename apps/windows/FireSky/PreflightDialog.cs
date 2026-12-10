using System.Text.Json.Nodes;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace FireSky;

/// <summary>
/// 预检对话框（对齐 macOS PreflightView）：数据集行、发布核验、准备下载，
/// 以及周期龄确认（未核验/非最新发布需显式确认后才发起 forecast）。
/// WinUI 不允许同时打开两个 ContentDialog，周期龄确认复用本对话框切换内容。
/// </summary>
public sealed class PreflightDialog : ContentDialog
{
    private sealed class CheckRow
    {
        internal required string Source { get; init; }
        internal required string Title { get; init; }
        internal required string Detail { get; init; }
        internal required string StatusBadge { get; init; }
        internal required bool Old { get; init; }
        internal required bool Ready { get; init; }
        internal required bool Verified { get; init; }
        internal required bool Latest { get; init; }
        internal required bool HistoricalLocalOnly { get; init; }
    }

    private readonly EngineClient engine;
    private readonly string kind;
    private readonly JsonObject payload;
    private readonly bool isNowcast;
    private readonly StackPanel rows = new() { Spacing = 0 };
    private readonly TextBlock headerSubtitle = new() { FontSize = 12, Opacity = .78, TextWrapping = TextWrapping.Wrap };
    private readonly TextBlock state = new() { TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true };
    private readonly StackPanel publicationsPending = new()
    {
        Orientation = Orientation.Horizontal,
        Spacing = 6,
        Visibility = Visibility.Collapsed,
        Children =
        {
            new ProgressRing { Width = 12, Height = 12, IsActive = true },
            new TextBlock { Text = L10n.T("正在核验最新发布周期…"), FontSize = 11, Opacity = .72 },
        },
    };
    private readonly Border beforeDownloadHint;
    private readonly CheckBox autoStartCheck = new()
    {
        Content = L10n.T("下载完成后自动开始预测"),
        IsChecked = true,
        Visibility = Visibility.Collapsed,
    };
    private readonly Button quickSwitchAerosol = new()
    {
        Visibility = Visibility.Collapsed,
        HorizontalAlignment = HorizontalAlignment.Left,
    };
    private readonly ProgressBar bar = new() { Minimum = 0, Maximum = 100, Visibility = Visibility.Collapsed };
    private readonly Button refresh = new() { Content = new SymbolIcon(Symbol.Refresh) };
    private readonly Grid dialogContent;
    private readonly Grid preflightBody;
    private readonly Action<string>? onSwitchAerosolSource;
    private CancellationTokenSource? operation;
    private string? session;
    private bool ready, working, closed;
    private int revision;
    private string mode = "preflight";
    private List<CheckRow> checkRows = [];
    /// <summary>周期龄确认后的 forecast 参数：带 confirmed 标记的会话。</summary>
    public string? ConfirmedSession { get; private set; }
    public bool CycleAgeConfirmed { get; private set; }

    public PreflightDialog(EngineClient engine, string kind, JsonObject payload, Action<string>? onSwitchAerosolSource = null)
    {
        this.engine = engine;
        this.kind = kind;
        this.payload = payload;
        this.onSwitchAerosolSource = onSwitchAerosolSource;
        isNowcast = kind == "nowcast";
        var confirmTitle = isNowcast ? L10n.T("确定分析") : L10n.T("确定预测");
        Title = isNowcast ? L10n.T("实况准备") : L10n.T("预测准备");
        PrimaryButtonText = L10n.T("下载缺失数据");
        SecondaryButtonText = confirmTitle;
        IsSecondaryButtonEnabled = false;
        CloseButtonText = L10n.T("取消");
        IsPrimaryButtonEnabled = false;
        DefaultButton = ContentDialogButton.Primary;
        autoStartCheck.Content = isNowcast ? L10n.T("下载完成后自动开始分析") : L10n.T("下载完成后自动开始预测");
        autoStartCheck.Checked += (_, _) => { if (!working) Busy(false); };
        autoStartCheck.Unchecked += (_, _) => { if (!working) Busy(false); };
        quickSwitchAerosol.Click += async (_, _) =>
        {
            if (working) return;
            var current = MainWindow.StringOrNull(payload["aerosol_source"]) ?? "cams";
            var next = current == "geos-fp" ? "cams" : "geos-fp";
            payload["aerosol_source"] = next;
            onSwitchAerosolSource?.Invoke(next);
            quickSwitchAerosol.Visibility = Visibility.Collapsed;
            await Check();
        };
        var content = new StackPanel { Spacing = 16, MinWidth = 460 };
        var header = new StackPanel { Spacing = 6 };
        header.Children.Add(new TextBlock
        {
            Text = MainWindow.StringOrNull(payload["name"]) is { Length: > 0 } titleName ? titleName : L10n.T("本次区域"),
            FontSize = 16, FontWeight = Microsoft.UI.Text.FontWeights.SemiBold,
        });
        headerSubtitle.Text = FormatContextSubtitle();
        header.Children.Add(headerSubtitle);
        var headerGrid = new Grid();
        headerGrid.Children.Add(header);
        refresh.HorizontalAlignment = HorizontalAlignment.Right;
        refresh.VerticalAlignment = VerticalAlignment.Center;
        ToolTipService.SetToolTip(refresh, L10n.T("重新检查"));
        Grid.SetColumn(refresh, 1);
        headerGrid.ColumnDefinitions.Add(new() { Width = new GridLength(1, GridUnitType.Star) });
        headerGrid.ColumnDefinitions.Add(new() { Width = GridLength.Auto });
        headerGrid.Children.Add(refresh);
        content.Children.Add(headerGrid);
        content.Children.Add(rows);
        var hintStack = new StackPanel { Spacing = 4 };
        hintStack.Children.Add(new TextBlock
        {
            Text = L10n.T("下载前先知道"),
            FontSize = 12,
            FontWeight = Microsoft.UI.Text.FontWeights.SemiBold,
        });
        hintStack.Children.Add(new TextBlock
        {
            Text = L10n.T("首次下载耗时取决于本机缺失的数据集与网络。上方只列本次预测所需文件；已下载文件不会重复下载，过程中可取消，失败项会保留并提示重试。"),
            FontSize = 11,
            Opacity = .75,
            TextWrapping = TextWrapping.Wrap,
            IsTextSelectionEnabled = true,
        });
        beforeDownloadHint = new Border
        {
            CornerRadius = new CornerRadius(8),
            Padding = new Thickness(12, 10, 12, 10),
            Background = MainWindow.ResolveThemeBrush("FireSkyGroupedCardBrush"),
            BorderBrush = MainWindow.ResolveThemeBrush("FireSkyGroupedBorderBrush"),
            BorderThickness = new Thickness(1),
            Visibility = Visibility.Collapsed,
            Child = hintStack,
        };
        content.Children.Add(beforeDownloadHint);
        content.Children.Add(autoStartCheck);
        content.Children.Add(bar);
        state.FontWeight = Microsoft.UI.Text.FontWeights.SemiBold;
        var stateRow = new StackPanel { Spacing = 6 };
        stateRow.Children.Add(state);
        stateRow.Children.Add(publicationsPending);
        content.Children.Add(stateRow);
        content.Children.Add(quickSwitchAerosol);
        Content = dialogContent = new Grid();
        preflightBody = WrapScrollable(content);
        dialogContent.Children.Add(preflightBody);
        Opened += async (_, _) => await Check();
        refresh.Click += async (_, _) => await Check();
        PrimaryButtonClick += async (_, e) =>
        {
            if (mode == "cycleage")
            {
                // Only a verified newer publication justifies preparing an update.
                e.Cancel = true;
                RestorePreflightMode();
                var deferral = e.GetDeferral();
                try
                {
                    if (HasConfirmedUpdate) await Prepare();
                    else await Check();
                }
                finally { deferral.Complete(); }
                return;
            }
            if (working || session == null) { e.Cancel = true; return; }
            if (ready)
            {
                if (NeedsCycleAgeConfirmation) { e.Cancel = true; ShowCycleAgeConfirm(); return; }
                ConfirmedSession = session;
                return;
            }
            e.Cancel = true;
            var prepareDeferral = e.GetDeferral();
            try { await Prepare(); }
            finally { prepareDeferral.Complete(); }
        };
        SecondaryButtonClick += async (_, e) =>
        {
            if (mode == "cycleage")
            {
                // 次按钮「使用当前缓存继续」：提交会话并带 cycle_age_confirmed。
                ConfirmedSession = session;
                CycleAgeConfirmed = true;
                return;
            }
            e.Cancel = true;
            if (!ready || working || session == null || !HasConfirmedUpdate) return;
            var deferral = e.GetDeferral();
            try { await Prepare(); }
            finally { deferral.Complete(); }
        };
        CloseButtonClick += (_, e) =>
        {
            // 周期龄确认的「返回更新数据」回到预检界面（对齐 macOS 确认弹层取消），
            // 会话保留，用户可继续「更新数据」或「取消」。
            if (mode == "cycleage") { e.Cancel = true; RestorePreflightMode(); }
        };
        Closed += (_, _) =>
        {
            closed = true; revision++;
            var activeOp = operation;
            operation = null;
            activeOp?.Cancel();
            activeOp?.Dispose();
            if (ConfirmedSession == null && session != null)
                _ = engine.Call("dismiss", new() { ["session"] = session });
        };
    }

    private string ConfirmTitle => isNowcast ? L10n.T("确定分析") : L10n.T("确定预测");

    /// <summary>镜像引擎 needs_cycle_age_confirmation：就绪数据中存在未核验或非最新发布。</summary>
    private bool NeedsCycleAgeConfirmation =>
        ready && checkRows.Any(row => row.Ready && !row.HistoricalLocalOnly && (!row.Verified || !row.Latest));

    private bool HistoricalCacheMissing =>
        !ready && checkRows.Any(row => row.HistoricalLocalOnly && !row.Ready);

    private bool HasConfirmedUpdate =>
        checkRows.Any(row => row.Ready && !row.HistoricalLocalOnly && row.Verified && !row.Latest);

    /// <summary>周期龄确认弹层：列出过时/未核验数据源，主按钮「更新到最新数据」，
    /// 次按钮「使用当前缓存继续」，返回回到预检（对齐 macOS CycleAgeConfirmSheet）。</summary>
    private void ShowCycleAgeConfirm()
    {
        mode = "cycleage";
        Title = L10n.T("数据周期确认");
        IsPrimaryButtonEnabled = !working && session != null;
        IsSecondaryButtonEnabled = !working && session != null;
        PrimaryButtonText = L10n.T(HasConfirmedUpdate ? "更新到最新数据" : "重新检查");
        SecondaryButtonText = L10n.T("使用当前缓存继续");
        CloseButtonText = L10n.T("返回");
        DefaultButton = ContentDialogButton.Primary;
        refresh.IsEnabled = false;

        var flagged = checkRows.Where(row => row.Ready && !row.HistoricalLocalOnly && (!row.Verified || !row.Latest)).ToList();
        var body = new StackPanel { Spacing = 14, MinWidth = 460 };

        var intro = new Grid { ColumnSpacing = 12 };
        intro.ColumnDefinitions.Add(new() { Width = GridLength.Auto });
        intro.ColumnDefinitions.Add(new() { Width = new GridLength(1, GridUnitType.Star) });
        var iconBox = new Border
        {
            Width = 38, Height = 38, CornerRadius = new CornerRadius(10),
            Background = new Microsoft.UI.Xaml.Media.SolidColorBrush(Windows.UI.Color.FromArgb(0x22, 0xD2, 0x5A, 0x36)),
            Child = new FontIcon
            {
                Glyph = "\uE823", FontSize = 18,
                Foreground = new Microsoft.UI.Xaml.Media.SolidColorBrush(Windows.UI.Color.FromArgb(0xFF, 0xD2, 0x5A, 0x36)),
            },
        };
        var introText = new TextBlock
        {
            Text = L10n.T("以下本地数据源尚未核验为最新发布周期；使用旧周期可立即出图，但临近起报切换时结果可能略有偏差。"),
            TextWrapping = TextWrapping.Wrap,
            IsTextSelectionEnabled = true,
            FontSize = 12,
            Opacity = .85,
            VerticalAlignment = VerticalAlignment.Center,
        };
        Grid.SetColumn(introText, 1);
        intro.Children.Add(iconBox);
        intro.Children.Add(introText);
        body.Children.Add(intro);

        var listPanel = new StackPanel { Spacing = 0 };
        for (var i = 0; i < flagged.Count; i++)
        {
            var row = flagged[i];
            var line = new Grid { Padding = new Thickness(12, 10, 12, 10), ColumnSpacing = 10 };
            line.ColumnDefinitions.Add(new() { Width = new GridLength(24) });
            line.ColumnDefinitions.Add(new() { Width = new GridLength(1, GridUnitType.Star) });
            line.ColumnDefinitions.Add(new() { Width = GridLength.Auto });
            line.Children.Add(new SymbolIcon(row.Source == "hsd" ? Symbol.Globe : Symbol.Save)
            {
                VerticalAlignment = VerticalAlignment.Center,
            });
            var textCol = new StackPanel { Spacing = 2 };
            textCol.Children.Add(new TextBlock
            {
                Text = row.Title,
                FontWeight = Microsoft.UI.Text.FontWeights.SemiBold,
            });
            textCol.Children.Add(new TextBlock
            {
                Text = row.Detail,
                FontSize = 12,
                Opacity = .75,
                TextWrapping = TextWrapping.Wrap,
            });
            Grid.SetColumn(textCol, 1);
            line.Children.Add(textCol);

            var chip = MainWindow.CreateStatusChip(row.StatusBadge, row.Old ? "update" : "unverified");
            Grid.SetColumn(chip, 2);
            line.Children.Add(chip);
            listPanel.Children.Add(line);

            if (i < flagged.Count - 1)
            {
                listPanel.Children.Add(new Border
                {
                    BorderThickness = new Thickness(0, 0, 0, 1),
                    BorderBrush = (Microsoft.UI.Xaml.Media.Brush)Application.Current.Resources["CardStrokeColorDefaultBrush"],
                });
            }
        }

        body.Children.Add(new Border
        {
            CornerRadius = new CornerRadius(8),
            BorderThickness = new Thickness(1),
            BorderBrush = (Microsoft.UI.Xaml.Media.Brush)Application.Current.Resources["CardStrokeColorDefaultBrush"],
            Background = (Microsoft.UI.Xaml.Media.Brush)Application.Current.Resources["LayerFillColorDefaultBrush"],
            Child = listPanel,
        });

        dialogContent.Children.Clear();
        dialogContent.Children.Add(WrapScrollable(body));
    }

    private void RestorePreflightMode()
    {
        mode = "preflight";
        Title = isNowcast ? L10n.T("实况准备") : L10n.T("预测准备");
        PrimaryButtonText = ready ? ConfirmTitle : L10n.T("下载缺失数据");
        SecondaryButtonText = ready ? (HasConfirmedUpdate ? L10n.T("更新数据") : "") : ConfirmTitle;
        CloseButtonText = L10n.T("取消");
        IsPrimaryButtonEnabled = !working && session != null;
        IsSecondaryButtonEnabled = !working && ready && HasConfirmedUpdate && session != null;
        DefaultButton = ContentDialogButton.Primary;
        refresh.IsEnabled = !working;
        dialogContent.Children.Clear();
        dialogContent.Children.Add(preflightBody);
        Busy(working);
    }

    private static Grid WrapScrollable(StackPanel content)
    {
        var scroll = new ScrollViewer
        {
            Content = content, MaxHeight = 420, VerticalScrollBarVisibility = ScrollBarVisibility.Auto,
        };
        var grid = new Grid();
        grid.Children.Add(scroll);
        return grid;
    }

    private void Busy(bool value)
    {
        working = value;
        refresh.IsEnabled = !value && mode == "preflight";
        autoStartCheck.Visibility = mode == "preflight" && !ready && session != null
            ? Visibility.Visible : Visibility.Collapsed;
        autoStartCheck.IsEnabled = !value;
        PrimaryButtonText = mode == "cycleage" ? L10n.T(HasConfirmedUpdate ? "更新到最新数据" : "重新检查")
            : HistoricalCacheMissing ? L10n.T("历史缓存不完整")
            : ready ? ConfirmTitle
            : autoStartCheck.IsChecked == true
                ? (isNowcast ? L10n.T("下载并开始分析") : L10n.T("下载并开始预测"))
                : L10n.T("下载缺失数据");
        SecondaryButtonText = mode == "cycleage" ? L10n.T("使用当前缓存继续")
            : ready ? (HasConfirmedUpdate ? L10n.T("更新数据") : "") : ConfirmTitle;
        IsPrimaryButtonEnabled = !value && session != null && !HistoricalCacheMissing;
        IsSecondaryButtonEnabled = !value && session != null && (mode == "cycleage" || (ready && HasConfirmedUpdate));
        if (GetTemplateChild("SecondaryButton") is Button secondary)
        {
            var tip = mode == "cycleage"
                ? L10n.T("使用当前本地缓存直接继续预测")
                : ready ? L10n.T("更新本次预测所需数据") : L10n.T("需先下载数据方可预测");
            ToolTipService.SetToolTip(secondary, tip);
            Microsoft.UI.Xaml.Automation.AutomationProperties.SetHelpText(secondary, tip);
        }
        bar.Visibility = value ? Visibility.Visible : Visibility.Collapsed;
        bar.IsIndeterminate = value;
    }

    private CancellationTokenSource ResetOperation()
    {
        var previous = operation;
        var next = new CancellationTokenSource();
        operation = next;
        previous?.Cancel();
        previous?.Dispose();
        return next;
    }

    private async Task Check()
    {
        if (working || mode != "preflight") return;
        var current = ++revision;
        var old = session; session = null; ready = false;
        if (old != null) _ = engine.Call("dismiss", new() { ["session"] = old });
        var cts = ResetOperation();
        Busy(true); state.Text = L10n.T("正在检查本地数据");
        headerSubtitle.Text = FormatContextSubtitle();
        beforeDownloadHint.Visibility = Visibility.Collapsed;
        publicationsPending.Visibility = Visibility.Collapsed;
        try
        {
            var response = await engine.Call("check",
                new() { ["kind"] = kind, ["payload"] = payload.DeepClone() },
                cancellation: cts.Token);
            if (closed || current != revision)
            {
                if (MainWindow.StringOrNull(response["session"]) is { Length: > 0 } stale)
                    _ = engine.Call("dismiss", new() { ["session"] = stale });
                return;
            }
            session = MainWindow.StringOrNull(response["session"]);
            Render(response);
        }
        catch (Exception error)
        {
            if (!closed) state.Text = FriendlyMessages.Map(error.Message);
        }
        finally { Busy(false); }
        if (!closed && current == revision && session != null) _ = Publications(current, session, cts.Token);
    }

    private async Task Publications(int current, string token, CancellationToken cancellationToken)
    {
        publicationsPending.Visibility = Visibility.Visible;
        try
        {
            var response = await engine.Call("publications", new() { ["session"] = token },
                cancellation: cancellationToken);
            if (!closed && current == revision && !working) { Render(response); Busy(false); }
        }
        catch (Exception) { /* Local readiness does not depend on provider availability. */ }
        finally
        {
            if (!closed && current == revision) publicationsPending.Visibility = Visibility.Collapsed;
        }
    }

    private async Task Prepare()
    {
        if (session == null || working || mode != "preflight") return;
        revision++; ready = false; quickSwitchAerosol.Visibility = Visibility.Collapsed;
        publicationsPending.Visibility = Visibility.Collapsed;
        var cts = ResetOperation();
        Busy(true); state.Text = L10n.T("正在准备数据");
        var shouldAutoStart = autoStartCheck.IsChecked == true;
        try
        {
            var response = await engine.Call("prepare", new() { ["session"] = session },
                progress: e => DispatcherQueue.TryEnqueue(() =>
                {
                    if (closed || mode != "preflight" || !ReferenceEquals(operation, cts)) return;
                    bar.IsIndeterminate = false;
                    bar.Value = Math.Clamp(MainWindow.DoubleValue(e["percent"]) ?? 0, 0, 100);
                    var message = MainWindow.StringOrNull(e["message"]);
                    var src = MainWindow.Text(e, "source");
                    state.Text = string.IsNullOrEmpty(message)
                        ? (L10n.IsEnglish ? $"Preparing {src} · {bar.Value:0}%" : $"正在准备 {src} · {bar.Value:0}%")
                        : message;
                }), cancellation: cts.Token);
            if (!closed && mode == "preflight")
            {
                Render(response);
                if (shouldAutoStart && ready && !NeedsCycleAgeConfirmation)
                {
                    ConfirmedSession = session;
                    Hide();
                }
            }
        }
        catch (Exception error)
        {
            if (!closed && mode == "preflight")
            {
                state.Text = FriendlyMessages.Map(error.Message);
                UpdateQuickSwitchAerosol(error.Message);
            }
        }
        finally { Busy(false); }
    }

    private void Render(JsonObject response)
    {
        var report = response["report"];
        ready = MainWindow.BoolValue(report, "ready") == true;
        checkRows = [];
        rows.Children.Clear();
        var missing = new List<string>();
        var updates = new List<string>();
        var datasetRows = (report?["datasets"] as JsonArray ?? new())
            .OfType<JsonObject>().ToList();
        for (var index = 0; index < datasetRows.Count; index++)
        {
            var item = datasetRows[index];
            var source = MainWindow.Text(item, "source");
            var aerosolSrc = MainWindow.Text(item, "aerosol_source");
            var title = source == "ecmwf" ? "EC"
                : source == "cams" && aerosolSrc == "geos-fp" ? "GEOS-FP"
                : source == "geos-fp" ? "GEOS-FP"
                : source == "hsd" ? L10n.T("卫星帧")
                : source.ToUpperInvariant();
            var available = MainWindow.BoolValue(item, "ready") == true;
            var verified = MainWindow.BoolValue(item, "verified") == true;
            var latest = MainWindow.BoolValue(item, "is_latest") == true;
            var old = verified && !latest;
            var countRaw = MainWindow.DoubleValue(item["missing_count"]) ?? 0;
            var count = countRaw > 0 ? (int)Math.Min(Math.Round(countRaw), int.MaxValue) : 0;
            var policy = MainWindow.Text(item, "policy");
            var historicalLocalOnly = policy is "past-local-cache-only" or "past_local_only"
                || MainWindow.BoolValue(item, "historical_local_only") == true;
            var baseDetail = historicalLocalOnly
                ? !available ? L10n.T("本地历史缓存不完整，无法联网补齐")
                    : !verified ? L10n.T("已找到历史缓存，发布周期未核验")
                    : !latest ? L10n.T("已找到历史缓存，但存在较新发布周期")
                    : L10n.T("已找到历史缓存，发布周期已核验")
                : !available ? (count > 0 ? L10n.T("本次预测数据不完整") : L10n.T("尚未下载本次预测数据"))
                    : old ? L10n.T("有新发布的数据可更新") : verified ? L10n.T("发布周期已核验") : L10n.T("更新待核验");
            var selectedCycle = MainWindow.StringOrNull(item["request_cycle"]);
            if (string.IsNullOrWhiteSpace(selectedCycle))
                selectedCycle = MainWindow.Text(item, "latest_local_cycle");
            var cycleHint = FormatCycleHint(
                selectedCycle,
                MainWindow.Text(item, "latest_available_cycle_utc"));
            var coreDetail = cycleHint.Length > 0 ? $"{baseDetail} · {cycleHint}" : baseDetail;
            var detail = historicalLocalOnly ? L10n.T("旧日期仅本地缓存 · ") + coreDetail : coreDetail;
            var badgeText = !available
                ? historicalLocalOnly ? L10n.T("历史缓存缺失") : L10n.T("需下载")
                : historicalLocalOnly ? L10n.T("历史缓存")
                : old ? L10n.T("可更新") : verified ? L10n.T("已下载") : L10n.T("待核验");
            var chipState = !available ? "pending" : historicalLocalOnly ? "done" : old ? "update" : verified ? "done" : "unverified";
            checkRows.Add(new CheckRow
            {
                Source = source, Title = title, Detail = detail, StatusBadge = badgeText,
                Old = old, Ready = available, Verified = verified, Latest = latest,
                HistoricalLocalOnly = historicalLocalOnly,
            });
            if (!available) missing.Add(title);
            if (available && !historicalLocalOnly && verified && !latest) updates.Add(title);
            var line = new Grid { Padding = new Thickness(0, 14, 0, 14), ColumnSpacing = 12 };
            line.ColumnDefinitions.Add(new() { Width = new GridLength(32) });
            line.ColumnDefinitions.Add(new() { Width = new GridLength(1, GridUnitType.Star) });
            line.ColumnDefinitions.Add(new() { Width = GridLength.Auto });
            line.Children.Add(new SymbolIcon(source == "hsd" ? Symbol.Globe : Symbol.Save));
            var labels = new StackPanel { Spacing = 4 };
            labels.Children.Add(new TextBlock
            {
                Text = title, FontWeight = Microsoft.UI.Text.FontWeights.SemiBold,
            });
            labels.Children.Add(new TextBlock
            {
                Text = detail,
                FontSize = 12, Opacity = .8, TextWrapping = TextWrapping.Wrap,
            });
            Grid.SetColumn(labels, 1);
            line.Children.Add(labels);
            var chip = MainWindow.CreateStatusChip(badgeText, chipState);
            Grid.SetColumn(chip, 2);
            line.Children.Add(chip);
            rows.Children.Add(line);
            if (index < datasetRows.Count - 1)
                rows.Children.Add(new Microsoft.UI.Xaml.Controls.Border
                {
                    BorderThickness = new Thickness(0, 0, 0, 1),
                    BorderBrush = (Microsoft.UI.Xaml.Media.Brush)Application.Current.Resources
                        ["CardStrokeColorDefaultBrush"],
                });
        }
        beforeDownloadHint.Visibility = !ready && checkRows.Count > 0 && !HistoricalCacheMissing
            ? Visibility.Visible : Visibility.Collapsed;
        var sep = L10n.IsEnglish ? ", " : "、";
        state.Text = !ready && HistoricalCacheMissing ? L10n.T("历史缓存不完整，无法预测")
            : !ready && missing.Count > 0 && updates.Count > 0
                ? $"{L10n.T("需下载")} {string.Join(sep, missing)} · {L10n.T("可更新")} {string.Join(sep, updates)}"
            : !ready ? L10n.T("需下载") + " " + string.Join(sep, missing)
            : updates.Count > 0 ? (L10n.IsEnglish ? $"Data ready; update available for {string.Join(sep, updates)}" : $"数据已齐，可更新 {string.Join(sep, updates)}")
            : isNowcast ? L10n.T("数据已齐，可开始分析") : L10n.T("数据已齐，可开始预测");
        headerSubtitle.Text = FormatContextSubtitle();
        Busy(false);
    }

    private string FormatContextSubtitle()
    {
        var sep = L10n.IsEnglish ? ", " : "、";
        var location = MainWindow.StringOrNull(payload["name"])?.Trim();
        if (string.IsNullOrEmpty(location) && payload["regions"] is JsonArray regions)
        {
            var names = regions.Select(MainWindow.StringOf)
                .Where(s => s.Length > 0).ToList();
            if (names.Count > 0) location = string.Join(sep, names);
        }
        var date = MainWindow.Text(payload, "target_date");
        var phenom = MainWindow.Text(payload, "phenomenon") switch
        {
            "dawn" => L10n.T("朝霞"),
            "dusk" => L10n.T("晚霞"),
            _ => "",
        };
        return string.Join(" · ", new[] { location ?? "", date, phenom }.Where(s => s.Length > 0));
    }

    private void UpdateQuickSwitchAerosol(string? rawError)
    {
        if (onSwitchAerosolSource == null || string.IsNullOrWhiteSpace(rawError))
        {
            quickSwitchAerosol.Visibility = Visibility.Collapsed;
            return;
        }
        var current = MainWindow.StringOrNull(payload["aerosol_source"]) ?? "cams";
        var isGeosErr = rawError.Contains("GEOS-FP", StringComparison.OrdinalIgnoreCase);
        var isCamsErr = rawError.Contains("CAMS", StringComparison.OrdinalIgnoreCase)
            || rawError.Contains("ADS", StringComparison.OrdinalIgnoreCase)
            || rawError.Contains("cdsapi", StringComparison.OrdinalIgnoreCase);
        if (current == "geos-fp" && isGeosErr)
        {
            quickSwitchAerosol.Content = L10n.T("临时改用 CAMS 重新检查");
            quickSwitchAerosol.Visibility = Visibility.Visible;
        }
        else if (current != "geos-fp" && isCamsErr)
        {
            quickSwitchAerosol.Content = L10n.T("临时改用 GEOS-FP 重新检查");
            quickSwitchAerosol.Visibility = Visibility.Visible;
        }
        else
        {
            quickSwitchAerosol.Visibility = Visibility.Collapsed;
        }
    }

    private static string ShortCycleLabel(string raw)
    {
        return string.Join(" / ", raw.Split(" / ").Select(part =>
        {
            var s = part.Trim();
            return s.Length >= 13 && s[4] == '-' && (s[10] == 'T' || s[10] == ' ')
                ? $"{s.Substring(5, 5)} {s.Substring(11, 2)}Z"
                : s;
        }));
    }

    private static string FormatCycleHint(string localCycle, string latestCycle)
    {
        var l = ShortCycleLabel(localCycle);
        var r = ShortCycleLabel(latestCycle);
        if (l.Length > 0 && r.Length > 0 && l != r)
            return L10n.IsEnglish
                ? $"Selected forecast cycle {l} / Latest published cycle {r}"
                : $"本次预测周期 {l} / 最新发布周期 {r}";
        if (l.Length > 0)
            return L10n.IsEnglish ? $"Selected forecast cycle {l}" : $"本次预测周期 {l}";
        if (r.Length > 0)
            return L10n.IsEnglish ? $"Latest published cycle {r}" : $"最新发布周期 {r}";
        return "";
    }
}
