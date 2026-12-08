package com.firesky.mobile.ui

import androidx.annotation.StringRes
import androidx.compose.runtime.Composable
import androidx.compose.ui.res.stringResource
import com.firesky.mobile.R
import org.json.JSONObject
import java.time.LocalDateTime
import java.time.format.DateTimeFormatter
import kotlin.math.roundToInt

/**
 * 结果展示格式化 —— 移植 Workbench.swift 的 format/percent/timeLabel/windowLabel/metricValue。
 * 输入为桌面 JSON-lines 协议的 report 对象（键名零改动）。
 */

fun JSONObject?.optNum(key: String): Double? =
    this?.optDouble(key)?.takeUnless { it.isNaN() }

fun JSONObject?.optNumAt(path: String, key: String): Double? =
    this?.optJSONObject(path)?.optNum(key)

/** 安全读取字符串字段，将 JSON `null` 视作缺失而非字面量 `"null"`。 */
fun JSONObject?.optCleanString(key: String, fallback: String = ""): String =
    if (this == null || isNull(key)) fallback else optString(key, fallback)

/** 数值格式化（同 Swift format(_:digits:)，缺省 "—"）。 */
fun fmt(value: Double?, digits: Int = 2): String =
    value?.let { "%.${digits}f".format(it) } ?: "—"

/** 百分数（同 Swift percent(_:)，缺省 "--"）。 */
fun percent(value: Double?): String =
    value?.let { "%.0f%%".format(it * 100) } ?: "--"

/** ISO 本地时间 → "HH:mm"（同 Swift timeLabel：取第 11–15 位）。 */
fun timeLabel(value: String?): String =
    value?.takeIf { it.length >= 16 }?.substring(11, 16) ?: "—"

/** 推荐窗口（timing_window.start_time_local – end_time_local）。 */
fun windowLabel(report: JSONObject?): String {
    val window = report?.optJSONObject("timing_window") ?: return "--"
    return "${timeLabel(window.optString("start_time_local"))} – ${timeLabel(window.optString("end_time_local"))}"
}

/** 蓝调 / 金色时刻（light_windows.<key>.start_local – end_local）。 */
fun lightWindowRange(report: JSONObject?, key: String): String? {
    val window = report?.optJSONObject("light_windows")?.optJSONObject(key) ?: return null
    val start = timeLabel(window.optString("start_local"))
    val end = timeLabel(window.optString("end_local"))
    if (start == "—" || end == "—") return null
    return "$start–$end"
}

/** 解析本地 ISO 时间（yyyy-MM-ddTHH:mm:ss）供曲线 x 轴使用。 */
fun parseLocalTime(value: String?): LocalDateTime? = runCatching {
    LocalDateTime.parse(value, DateTimeFormatter.ISO_LOCAL_DATE_TIME)
}.getOrNull()

/** 模型展示色标记：ec → teal，gfs → warm。 */
const val MODEL_GFS = "gfs"
const val MODEL_EC = "ec"
val COMPARISON_MODELS = listOf(MODEL_GFS, MODEL_EC)

/** 指标卡规格（同 Workbench.swift metricSpec：key/标题/说明）。
 *  标题与说明为字符串资源引用（v1.9.5 i18n），显示处 stringResource 解析。 */
data class MetricSpec(val key: String, @StringRes val titleRes: Int, @StringRes val captionRes: Int)

val METRIC_GROUPS: List<Pair<Int, List<MetricSpec>>> = listOf(
    R.string.metric_group_cloud to listOf(
        MetricSpec("burnable", R.string.metric_burnable, R.string.metric_burnable_caption),
        MetricSpec("material", R.string.metric_material, R.string.metric_material_caption),
        MetricSpec("brightness", R.string.metric_brightness, R.string.metric_brightness_caption),
        MetricSpec("cloud_layer", R.string.metric_cloud_layer, R.string.metric_cloud_layer_caption),
    ),
    R.string.metric_group_optics to listOf(
        MetricSpec("aod", R.string.metric_aod, R.string.metric_aod_caption),
        MetricSpec("incoming", R.string.metric_incoming, R.string.metric_incoming_caption),
        MetricSpec("contrast", R.string.metric_contrast, R.string.metric_contrast_caption),
    ),
    R.string.metric_group_reliability to listOf(
        MetricSpec("duration", R.string.metric_duration, R.string.metric_duration_caption),
        MetricSpec("confidence", R.string.metric_confidence, R.string.metric_confidence_caption),
        MetricSpec("convective", R.string.metric_convective, R.string.metric_convective_caption),
    ),
)

/** 主要云层区间（km AGL，缺省 "—"）。 */
fun cloudLayerMetricValue(report: JSONObject?): String {
    if (report == null) return "—"
    val base = report.optNum("dominant_burnable_cloud_base_agl_mean_m") ?: return "—"
    val top = report.optNum("dominant_burnable_cloud_top_agl_mean_m") ?: return "—"
    if (top < base) return "—"
    return "%.1f–%.1f km".format(base / 1000.0, top / 1000.0)
}

/** 指标取值映射（同 Workbench.swift metricValue）。 */
fun metricValue(key: String, report: JSONObject?): String {
    if (report == null) return "--"
    val components = report.optJSONObject("quality_components") ?: JSONObject()
    return when (key) {
        "aod" -> fmt(components.optNum("quality_aod550") ?: report.optNum("quality_aod550"))
        "cloud_layer" -> cloudLayerMetricValue(report)
        "duration" -> fmt(report.optNum("duration_minutes") ?: components.optNum("duration_minutes"), 0)
        "confidence" -> percent(report.optNum("confidence_score"))
        "convective" -> fmt(report.optNum("convective_risk"))
        "disagreement" -> fmt(report.optNum("model_disagreement_score"))
        "burnable" -> percent(
            components.optNum("burnable_cloud_coverage_effective")
                ?: report.optNum("burnable_cloud_coverage_effective"),
        )
        "material" -> percent(components.optNum("cloud_material"))
        "brightness" -> percent(components.optNum("brightness_color"))
        "incoming" -> fmt(components.optNum("incoming_aod_illumination_factor"))
        "contrast" -> fmt(components.optNum("observer_aod_contrast_factor"))
        else -> "--"
    }
}

/** 起报周期标签（e.g. "2026-11-12 06:00Z"）。 */
fun cycleLabel(model: String, report: JSONObject?): String? {
    val cycles = report?.optJSONObject("model_cycles")
    val value = cycles?.optString(model, "")?.ifEmpty { null }
        ?: report?.optString("cycle_time_utc", "")?.ifEmpty { null }
        ?: return null
    if (value.length < 16) return null
    val text = value.substring(0, 16).replace("T", " ")
    return if (value.contains("+00:00") || value.endsWith("Z")) "${text}Z" else text
}

/** 云属代码 → 中文名（供非 Composable 场景与单元测试使用）。 */
fun genusChineseName(value: String): String = when (value) {
    "cirrus" -> "卷云"
    "cirrocumulus" -> "卷积云"
    "cirrostratus" -> "卷层云"
    "altocumulus" -> "高积云"
    "altostratus" -> "高层云"
    "nimbostratus" -> "雨层云"
    "stratocumulus" -> "层积云"
    "stratus" -> "层云"
    "cumulus" -> "积云"
    "cumulonimbus" -> "积雨云"
    else -> value.replace("_", " ")
}

/** 解析后的云属代理结构（纯函数，便于单测验证）。 */
data class CloudGenusBrief(
    val genusKey: String,
    val confidencePercent: Int?,
    val isCompatibleFallback: Boolean,
)

fun parseCloudGenusBrief(proxy: JSONObject?): CloudGenusBrief? {
    if (proxy == null) return null
    val label = proxy.optString("label", "unknown")
    val conf = proxy.optNum("confidence")?.takeIf { it.isFinite() }?.let { (it * 100.0).roundToInt() }
    if (label != "unknown" && label.isNotEmpty()) {
        return CloudGenusBrief(label, conf, isCompatibleFallback = false)
    }
    val compatible = proxy.optJSONArray("compatible_genera") ?: return null
    for (i in 0 until compatible.length()) {
        val first = compatible.optString(i)
        if (first.isNotEmpty()) {
            return CloudGenusBrief(first, confidencePercent = null, isCompatibleFallback = true)
        }
    }
    return null
}

/** 非 UI 场景下的中文云属代理摘要（同 macOS `cloudGenusBrief`）。 */
fun cloudGenusRawBrief(proxy: JSONObject?): String? {
    val parsed = parseCloudGenusBrief(proxy) ?: return null
    val name = genusChineseName(parsed.genusKey)
    return if (parsed.isCompatibleFallback) {
        "${name}等（代理）"
    } else if (parsed.confidencePercent != null) {
        "$name（代理 ${parsed.confidencePercent}%）"
    } else {
        "$name（代理）"
    }
}

@Composable
fun genusDisplayName(raw: String): String = when (raw) {
    "cirrus" -> stringResource(R.string.genus_cirrus)
    "cirrocumulus" -> stringResource(R.string.genus_cirrocumulus)
    "cirrostratus" -> stringResource(R.string.genus_cirrostratus)
    "altocumulus" -> stringResource(R.string.genus_altocumulus)
    "altostratus" -> stringResource(R.string.genus_altostratus)
    "nimbostratus" -> stringResource(R.string.genus_nimbostratus)
    "stratocumulus" -> stringResource(R.string.genus_stratocumulus)
    "stratus" -> stringResource(R.string.genus_stratus)
    "cumulus" -> stringResource(R.string.genus_cumulus)
    "cumulonimbus" -> stringResource(R.string.genus_cumulonimbus)
    else -> raw.replace("_", " ")
}

@Composable
fun cloudGenusText(proxy: JSONObject?): String? {
    val parsed = parseCloudGenusBrief(proxy) ?: return null
    val name = genusDisplayName(parsed.genusKey)
    return when {
        parsed.isCompatibleFallback -> stringResource(R.string.cloud_genus_compatible_fmt, name)
        parsed.confidencePercent != null -> stringResource(R.string.cloud_genus_proxy_fmt, name, parsed.confidencePercent)
        else -> stringResource(R.string.cloud_genus_proxy_no_conf_fmt, name)
    }
}

@Composable
fun familyDisplayName(value: String?): String = when (value) {
    "high" -> stringResource(R.string.family_high)
    "middle" -> stringResource(R.string.family_middle)
    "low" -> stringResource(R.string.family_low)
    else -> stringResource(R.string.family_none)
}

@Composable
fun phaseDisplayName(value: String?): String = when (value) {
    "ice" -> stringResource(R.string.phase_ice)
    "water" -> stringResource(R.string.phase_water)
    "mixed" -> stringResource(R.string.phase_mixed)
    else -> stringResource(R.string.phase_unknown)
}

@Composable
fun modelSourceNote(model: String, report: JSONObject? = null): String =
    if (model == MODEL_EC) ecSourceRows(report).let { "EC Open Data · ${it[0].second} · ${it[4].second}" }
    else stringResource(R.string.model_source_gfs)

@Composable
fun ecSourceRows(report: JSONObject?): List<Pair<String, String>> {
    val p = report?.optJSONObject("ecmwf_provenance")
    val data = report?.optJSONObject("data_provenance")
    fun field(key: String): Any? = p?.opt(key)?.takeUnless { it == JSONObject.NULL }
        ?: data?.opt(key)?.takeUnless { it == JSONObject.NULL }
    val missing = stringResource(R.string.ec_not_recorded)
    val semantics = field("cloud_semantics")?.toString().orEmpty()
    val clouds = when {
        semantics.startsWith("layer-hcc-mcc-lcc") -> stringResource(R.string.ec_cloud_layered)
        semantics.startsWith("tcc-horizontal") -> stringResource(R.string.ec_cloud_legacy)
        else -> missing
    }
    val reasons = field("unsupported_reasons") as? org.json.JSONArray
    val reasonLabels = mapOf(
        "unsupported_missing_model_level_cloud_fields" to stringResource(R.string.ec_missing_model_cloud),
        "public_open_data_only_total_cloud_cover" to stringResource(R.string.ec_legacy_cache),
    )
    val limits = reasons?.let { array -> (0 until array.length()).map { array.optString(it) }
        .filter { it.isNotBlank() }.joinToString(" · ") { reasonLabels[it] ?: it } }
        ?.takeIf { it.isNotEmpty() } ?: missing
    val phase = field("cloud_phase_semantics")?.toString()?.let {
        if (it == "unknown_without_model_level_clwc_ciwc") stringResource(R.string.ec_phase_unknown) else it
    } ?: missing
    val gate = field("surface_weather_gate") as? JSONObject
    val weather = if (gate?.optString("status") == "unavailable") stringResource(R.string.ec_weather_unavailable) else missing
    val aerosol = report?.optJSONObject("aerosol")?.optString("source")?.takeIf { it.isNotBlank() }
        ?: if (field("cams_cache_used") == true) "CAMS" else missing
    return listOf(
        stringResource(R.string.ec_cloud_source) to clouds,
        stringResource(R.string.ec_phase_limit) to phase,
        stringResource(R.string.ec_weather_gate) to weather,
        stringResource(R.string.ec_data_limits) to limits,
        stringResource(R.string.ec_aerosol_source) to aerosol,
    )
}

/** 经纬度按正负号区分 N/S、E/W，避免南/西半球显示为负值加 N/E。 */
fun formatLatLon(lat: Double, lon: Double, digits: Int = 4): String {
    val latHem = if (lat >= 0.0) "N" else "S"
    val lonHem = if (lon >= 0.0) "E" else "W"
    return "%.${digits}f° %s, %.${digits}f° %s".format(
        kotlin.math.abs(lat), latHem, kotlin.math.abs(lon), lonHem,
    )
}

/** F3：引擎内部状态码与协议级错误映射，抑制内部码（如 native-nowcast-map-publication-not-requested）。 */
fun friendlyEngineMessage(message: String): String {
    val text = message.trim()
    if (text.isEmpty() || text == "native-nowcast-map-publication-not-requested") return ""
    if (text.startsWith("another data sync round is active in another process")) {
        return "另一轮数据同步正在进行，本轮已让路；稍后会自动重试。"
    }
    return when (text) {
        "another prepare/forecast is active" -> "已有预测准备或计算正在进行，请等待完成或先取消，再发起本次操作。"
        "data sync skipped because another prepare/forecast is active" -> "预测准备或计算正在进行，本轮同步已让路；待当前操作完成后再同步。"
        "another data sync is active" -> "已有一轮数据同步正在进行，请稍候再试。"
        "network probe is already active" -> "网络探测正在进行，请稍候再试。"
        "desktop operation cancelled", "nowcast preparation cancelled", "nowcast operation cancelled" -> "操作已取消。"
        "nowcast targets more than four hours in the future" ->
            "实况观测仅支持距朝霞/晚霞时刻 4 小时以内的目标；当前时间距离太远，请在事件前 4 小时内再来，或改用单点/区域预测。"
        "native nowcast preparation requires two recent HSD frames" ->
            "实况分析需要最近两帧卫星数据，当前缓存不足；请检查网络后点击「下载缺失数据」重试。"
        "native nowcast preparation requires a non-fast context" ->
            "实况准备需要先完成完整预检，请刷新预检后再下载数据。"
        "nowcast GFS requirements exceed the bounded hour limit" ->
            "实况所需 GFS 时次超出上限，请刷新预检后重试；若持续出现请更换目标日期。"
        "HSD preflight frames missing", "HSD preflight frame time missing" ->
            "卫星数据预检结果不完整，请刷新预检后重试。"
        "nowcast cycle is missing" -> "实况数据周期缺失，请刷新预检后重试。"
        "native nowcast requires fresh paired motion for a future event" ->
            "未来时刻的实况分析需要最新成对卫星运动数据，请先点击「下载缺失数据」补齐卫星数据。"
        "HSD observation precedes GFS prior cycle" ->
            "卫星观测早于 GFS 先验周期，暂无可用组合；请稍后刷新预检重试。"
        "data cycle is unverified or older than the latest release; explicit cycle-age confirmation is required" ->
            "数据周期未核验或不是最新发布，请在确认提示中选择「使用当前缓存继续」，或先更新数据。"
        "explicit confirmation is required before forecast" -> "请先在预检窗口确认后再开始预测。"
        "inputs are missing; prepare data before forecasting" -> "本次预测数据不完整，请先点击「下载缺失数据」补齐。"
        "strict input integrity check failed" -> "数据完整性校验未通过，请重新下载本次数据后再试。"
        "assessment main bundle exceeds bounded output size" ->
            "区域范围或格点密度超出单次输出上限，请缩小区域、降低密度或改用自定义格点后重试。"
        "Himawari calibrated scan is outside the supported five-minute nowcast window" ->
            "卫星扫描与目标时刻相差超过 30 分钟，实况窗口尚未开启；请在朝霞/晚霞时刻前半小时再来，或改用单点/区域预测。"
        "cross-section offset must exactly match the event's five-minute grid" ->
            "剖面时刻与事件网格不匹配，请重新发起预测；若持续出现请刷新预检后重试。"
        "native terrain prepass did not produce a final event plan" ->
            "地形数据预下载未完成，请重试「下载缺失数据」；若持续失败请检查网络后刷新预检。"
        "unknown regional domain" -> "所选预测区域无效，请重新选择区域或自定义范围。"
        "invalid EC data operation/planning limits" ->
            "EC 数据计划超出规模限制，请缩小预测区域或减少目标日期后重试。"
        "data sync is not enabled" -> "后台数据同步未启用，请先在设置中开启。"
        "native-report-has-no-map-cells" -> "本次结果未生成地图格网（单点报告不含区域地图）。"
        else -> {
            val lower = text.lowercase()
            when {
                text.startsWith("data sync source ") && text.endsWith(" is not enabled in settings") -> {
                    val name = text.removePrefix("data sync source ").removeSuffix(" is not enabled in settings")
                    "数据源 ${name.uppercase()} 未在设置中启用，请先勾选后再同步。"
                }
                lower.startsWith("geos-fp http timed out") ->
                    "NASA GEOS-FP 响应超时，请稍后重试、检查代理，或临时改用 CAMS。"
                lower.startsWith("geos-fp http connect error") || lower.startsWith("geos-fp http request error") ->
                    "无法连接 NASA GEOS-FP 服务，请检查网络或代理设置，也可临时改用 CAMS。"
                lower.startsWith("no published geos-fp") || lower.startsWith("no usable geos-fp") ->
                    "暂未找到可用的 NASA GEOS-FP 预报周期，请稍后重试或临时改用 CAMS。"
                text.startsWith("all model forecasts failed") &&
                    (text.contains("wrapped GFS segments overlap") ||
                        text.contains("wrapped GFS segments carry different fields")) ->
                    "跨日界线区域的数据段拼接失败，请重新点击「开始预测」重试；若持续出现请刷新预检后重试。"
                text.startsWith("all model forecasts failed") ->
                    "模型预测失败，请检查数据完整性后重试；若持续出现请刷新预检或缩小预测区域。"
                else -> message
            }
        }
    }
}

/** AOD 汇总（同 ForecastComparison.AODSummary 的最小闭包：取两模型 aerosol.aod550）。 */
data class AodSummary(val values: List<Double>, val sources: List<String>, val detail: String) {
    val available: Boolean get() = values.isNotEmpty()
    val sourceKind: String
        get() = when {
            sources.isEmpty() || sources.all { it == "CAMS" } -> "cams"
            sources.all { it == "GEOS-FP" } -> "geos-fp"
            sources.all { it != "CAMS" && it != "GEOS-FP" } -> "other"
            else -> "mixed"
        }
    val value: String
        get() {
            val low = values.minOrNull() ?: return "--"
            val high = values.maxOrNull() ?: return "--"
            val first = "%.2f".format(low)
            val last = "%.2f".format(high)
            return if (first == last) first else "$first – $last"
        }
}

fun aodSummary(result: JSONObject?, modelReport: (String) -> JSONObject?): AodSummary {
    val values = mutableListOf<Double>()
    val sources = mutableListOf<String>()
    val details = mutableListOf<String>()
    for (model in COMPARISON_MODELS) {
        val report = modelReport(model) ?: continue
        val aerosol = report.optJSONObject("aerosol") ?: continue
        val number = aerosol.optNum("aod550") ?: continue
        if (!number.isFinite() || number < 0) continue
        val rawSource = aerosol.optString("source", "")
        val quality = aerosol.optString("quality", "").lowercase()
        val label = when {
            rawSource.lowercase().startsWith("geos") || quality == "geos-fp" -> "GEOS-FP"
            rawSource.lowercase().startsWith("cams") || quality == "cams" -> "CAMS"
            else -> "其他来源"
        }
        values.add(number)
        sources.add(label)
        details.add("${report.optString("anchor_local", "时刻未提供")} · %.4f".format(number) + " · $rawSource")
    }
    return AodSummary(values, sources, details.distinct().sorted().joinToString("\n").ifEmpty { "等待气溶胶环境读取" })
}

/** 单模型报告读取（result.model_results[model]；model_errors 非空时视作未完成）。 */
fun modelReport(result: JSONObject?, model: String): JSONObject? {
    if (result == null) return null
    val error = result.optJSONObject("model_errors")?.optString(model, "")
    if (!error.isNullOrEmpty()) return null
    return result.optJSONObject("model_results")?.optJSONObject(model)
}

fun modelError(result: JSONObject?, model: String): String? {
    val error = result?.optJSONObject("model_errors")?.optString(model, "")
    if (error.isNullOrEmpty()) return null
    val friendly = friendlyEngineMessage(error)
    return friendly.ifEmpty { null }
}
