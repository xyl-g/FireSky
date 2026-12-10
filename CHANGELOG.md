# 更新日志（Changelog）

产品版本遵循语义化版本（SemVer）。v1.0.0 起产品版本与 Rust 引擎
`engine/Cargo.toml` 的 `version` 一致；旧 Python 栈（`src/firesky/version.py`）
已于 2026-11-13 退役删除。

English: product releases follow SemVer. Since v1.0.0 the product version
matches the Rust engine crate version (`engine/Cargo.toml`); the legacy
Python stack (`src/firesky/version.py`) was retired on 2026-11-13.

## v2.7.2 (2026-12-10)

- **Windows 自更新条目上限修复（P0）**：将 `Updater.cs` 的 `MaxZipEntries` 从 `4096` 提升至 `65536`，适配包含完整 ecCodes 定义库的官方发行压缩包（约 6,600+ 条目），避免自更新误拒合法发行包。
  **Fix Windows self-updater ZIP entry limit (P0)**: raises `MaxZipEntries` in `Updater.cs` from `4096` to `65536` so official release archives shipping bundled ecCodes definitions (~6,600+ entries) are accepted during in-app updates.
- **Apple / Web 稳定性与交互缺陷修复（P1）**：macOS 启动时在 `FireSkyApp.init()` 一次性写入捆绑环境路径并移除运行时重复 `setenv` 竞态（`EngineClient.swift`）；macOS/iOS 全部 `JSONSerialization` 发送路径前增加 `isValidJSONObject` 与坐标/海拔/数值 `.isFinite` 范围校验（防 `NaN`/`Infinity` 触发 ObjC `NSInvalidArgumentException`），并对 iOS `MapViews` 与 `applyLocation` 补齐无效经纬度防御；Shared Web 为卫星垂直剖面增加 `angularDistance` 最近方位扇区吸附与单测（`profile-data.ts`、`profile-data.test.mjs`），修复 `heartbeat`/`onMount` 重连序列号竞态（`App.svelte`），并加 `open` 状态守卫防止重复调用 `showModal()`/`close()` 抛 `InvalidStateError`（`TaskHistoryView.svelte`）。版本全端对齐升级至 `2.7.2`（Android `versionCode 54 → 55`，iOS `CURRENT_PROJECT_VERSION 52 → 53`）。
  **Apple & Shared Web stability fixes (P1)**: configures bundle resource env vars once in `FireSkyApp.init()` without runtime `setenv` races (`EngineClient.swift`); adds `JSONSerialization.isValidJSONObject` preflight and `.isFinite`/range guards across macOS/iOS RPC/metadata/retention/MapKit coordinate paths (`FFIEngineClient.swift`, `Store.swift`, `RemoteHttpTransport.swift`, `Store+DataAndSync.swift`, `Store+Forecast.swift`, `MapViews.swift`); snaps Shared Web satellite cross-section `solarBearing` to the nearest sampled radial fan with unit coverage (`profile-data.ts`, `profile-data.test.mjs`), guards stale `heartbeat`/`onMount` probes against concurrent reconnects (`App.svelte`), and guards dialog `.open` state before `showModal()`/`close()` (`TaskHistoryView.svelte`). Versions aligned to `2.7.2` (Android `versionCode 54 → 55`, iOS `CURRENT_PROJECT_VERSION 52 → 53`).

## v2.7.1 (2026-12-10)

- **下线旧版 HTML 诊断报告与路由**：移除 `html_report.rs`、`report_publication.rs`、`report.css` 及 HTTP `/api/v1/firesky/reports/*` HTML 报告端点与前端入口，保留历史任务结果快照（含遗留 `html_report_url` 字段）向后兼容读取，并同步更新 API/配置文档与 Shared Web Playwright 用例。
  **Retire legacy HTML diagnostic reports**: removes `html_report.rs`, `report_publication.rs`, `report.css`, `/api/v1/firesky/reports/*` endpoints, and UI triggers while preserving backward-compatible snapshot restore for historical tasks carrying `html_report_url`, and updates API/config docs and Shared Web Playwright specs.
- **Rust 引擎与 HTTP / FFI / JNI 安全与并发加固**：`http/security.rs` 与 `http.rs` 收紧 HTTP Token/Origin/FIFO（`O_NONBLOCK`）校验、敏感字段脱敏及非 `staticlib` / 严格边界检查；`alert_rules.rs` 与 `desktop_network.rs` 修复 `is_loopback_host` / `is_disallowed_non_loopback_ip` 一致性（拒绝 `[::ffff:127.0.0.1]`、`localhost.`、`*.localhost`、`0.0.0.0/8` 与 CGNAT）；`desktop_delete.rs` 改为映射引用读取 fail-closed；`response_cache.rs` 修复未来 mtime 误剪刚提交代次；`glow_spectrum.rs` 补齐有效步空值守卫；抽离 `desktop_runtime::tracked_request_id` 供 `engine-mobile` 复用 `#[serde(deny_unknown_fields)]` 线协议解析，`engine-mobile` 引入 Condvar 生命周期串行化与 JNI `JNI_OnLoad`/嵌入 `\0` 校验。
  **Engine, HTTP & FFI/JNI security and runtime hardening**: tightens HTTP token/origin/FIFO (`O_NONBLOCK`) checks and payload secret redaction (`http/security.rs`, `http.rs`); aligns SSRF IPv4-mapped IPv6, `localhost.` / `*.localhost`, `0.0.0.0/8`, and CGNAT filtering (`alert_rules.rs`, `desktop_network.rs`); switches `desktop_delete.rs` snapshot map lookup to fail-closed; preserves recent generations under future mtimes in `response_cache.rs`; guards empty valid steps in `glow_spectrum.rs`; shares canonical `desktop_runtime::tracked_request_id` with `engine-mobile` alongside Condvar lifecycle serialization (`fsm_start`/`fsm_stop`) and JNI `JNI_OnLoad`/embedded-NUL checks.
- **全端客户端、更新器与本土化加固**：macOS 改用基于 `O_NONBLOCK` 管道的串行 `DispatchSourceRead` + `Darwin.read` 消除低于 64 KiB JSONL 响应阻塞与关闭竞态（`EngineClient.swift`），加固 `Updater.swift` 默认端口与 `..` 路径校验并修复测试夹具；Windows 收紧 `Updater.cs` 官方仓库资产/校验和地址、NTFS ADS `:` 条目拦截、`ping` 延时与 `%FIRESKY_UPD_SCRIPT%` 环境变量传参，支持 `MainWindow.xaml.cs` 本地 `\\?\C:\...` 前缀与盘符根目录，修复 `ResolveNowcastBearing` 方位角吸附与 `2^63` 整数溢出；Shared Web 增加严格 ASCII `sanitizeToken`、每请求 `inFlightIds` 归属令牌、360° 经度匹配与 `SettingsView` 重连并发保护；iOS 新增重定向前同源/凭据代理、正午 `DateComponents` 夏令时解析、延后 CAMS 提醒与扫码切换清 Token；Android 修复 `mobile_map.html` 跨日界线经度映射并加固 `AppUpdater` SemVer/体积/重定向边界。版本全端对齐升级至 `2.7.1`（Android `versionCode 53 → 54`，iOS `CURRENT_PROJECT_VERSION 51 → 52`）。
  **Cross-platform client, updater & localization hardening**: replaces blocking macOS `read(upToCount:)` pipe reads with a serial `O_NONBLOCK` `DispatchSourceRead` + `Darwin.read` loop (`EngineClient.swift`), adds default-port/`..` URL checks and staging cleanup in `Updater.swift`, and fixes Swift fixture/preflight checks; hardens Windows `Updater.cs` asset/checksum URLs, NTFS ADS `:` archive rejection, `ping` wait + `%FIRESKY_UPD_SCRIPT%` env passing, `\\?\C:\...` verbatim path & drive-root handling, bearing snapping, and `2^63` integer clamping; adds strict ASCII `sanitizeToken`, per-flight `inFlightIds` ownership tokens, 360° `sameLon`, and reconnect sequence guards in Shared Web; adds iOS pre-redirect same-origin/userinfo delegate (`RemoteHttpTransport.swift`), DST-safe noon `ObservationDate.date`, deferred CAMS reminder, and QR token clearing; and adds Android `mobile_map.html` dateline coordinate wrapping plus `AppUpdater` SemVer/size/redirect bounds. Bumps aligned versions to `2.7.1` (Android `versionCode 53 → 54`, iOS `CURRENT_PROJECT_VERSION 51 → 52`).

## v2.7.0 (2026-12-09)

- **霞光探针（Fire-Cloud Probe）移植与双口径诊断接口**：基于 `windy-plugin-fire-cloud-probe` v0.4.57（MIT 归属与完整许可见 `third_party/windy-plugin-fire-cloud-probe-LICENSE`）在 `engine/src/probe/` 新增 8 个原生模块（两态重叠、301 点 400–700 nm 太阳光谱、气块热力与风切变/SRH/Bunkers/CMA 风羽诊断、定性冰晶习性、云带、`10×20` 调色盘、光线追踪及 `firesky-fire-cloud-probe-v1` 合同）。接入本地 RPC `compute_fire_cloud_probe`、HTTP `POST /api/v1/firesky/forecasts/probe`（仅内联 `cross_section`）及桌面单点报告自动附加链路，支持 `hybrid`（默认）与 `sunsetbot_compat` 双口径；剖面新增可选自定义方位 `bearing_deg`、并排 Markov 路径矩阵与随高度变化的有效地球半径诊断，主评分默认保持 `legacy`，并新增实验性开关 `FIRESKY_NATIVE_SOLAR_CLOUD_MODEL=er_markov`（macOS 设置页可切换）。
  **Fire-cloud probe port & dual-mode diagnostic API**: ports 8 native modules under `engine/src/probe/` from `windy-plugin-fire-cloud-probe` v0.4.57 (MIT attribution and license in `third_party/windy-plugin-fire-cloud-probe-LICENSE`): two-state overlap, 301-point 400–700 nm solar spectrum, parcel thermodynamics & wind diagnostics (shear/SRH/Bunkers/CMA barb counts), qualitative ice-crystal habits, cloud bands, `10×20` palette, ray tracing, and the `firesky-fire-cloud-probe-v1` contract. Exposes RPC `compute_fire_cloud_probe`, HTTP `POST /api/v1/firesky/forecasts/probe` (inline `cross_section`), and desktop point-report auto-attachment with `hybrid` (default) and `sunsetbot_compat` modes. Adds optional custom cross-section azimuth `bearing_deg`, side-by-side Markov path matrices, height-varying effective Earth radius diagnostics, and opt-in `FIRESKY_NATIVE_SOLAR_CLOUD_MODEL=er_markov` (main scorer remains `legacy` by default; toggle available in macOS settings).
- **探空旁路数据支持与实况/界面体验打磨**：新增独立可选探空旁路模块 `engine/src/sounding.rs`（`sounding_surface`、`sounding_extra`、`sounding_extra_levels_hpa`），为 GFS 增补 `100/150/900/950/975/1000 hPa`、为 EC 增补 `100/150/1000 hPa` 及地面气压 / 2 m 温湿 / 10 m 风（`FIRESKY_INCLUDE_SOUNDING_LEVELS`，默认单点开启、纯区域排行关闭），不改动既有 GFS 11 层 / EC 9 层 / 24 列评分剖面且兼容旧缓存；同步完善 `glow_spectrum.rs` 路径色与光学厚度输出（路径变暗不覆盖正质量标签）、实况链路性能以及 macOS 剖面/实况/对比/提醒视图细节。
  **Optional sounding bypass arrays & nowcast/UI polish**: adds `engine/src/sounding.rs` (`sounding_surface`, `sounding_extra`, `sounding_extra_levels_hpa`) adding `100/150/900/950/975/1000 hPa` for GFS and `100/150/1000 hPa` for EC plus surface pressure, 2 m T/Td, and 10 m wind (`FIRESKY_INCLUDE_SOUNDING_LEVELS`, enabled by default for point forecasts and disabled for national ranking) without altering the fixed GFS 11-level / EC 9-level / 24-column scoring profiles while staying backward-compatible with legacy caches. Also enriches `glow_spectrum.rs` path colors/optical depths (preserving positive quality labels on darkened paths), refines nowcast pipelines, and polishes macOS cross-section, nowcast, comparison, and reminder views.
- **安全发布加固与探针/探空/缓存契约修复**：移除 `.github/workflows/pages.yml` 中的硬编码临时隧道 URL 与 Bearer Token；在 `.github/workflows/native-desktop.yml` 中对携带非空 `release_tag` 的 `workflow_dispatch` 强制启用 Android 正式签名；Web 报告预览改用 `buildSandboxedReportHtml`（`<iframe sandbox="" referrerpolicy="no-referrer" srcdoc="...">` + CSP `script-src 'none'`）。修复 `probe/overlap.rs` 边界与非有限 `path_km` / 晴空快路径，抽离共享 `buck_es_water_ice_hpa` / `buck_water_to_ice_ratio` 修正 EC 归一化冷卷云（`T ≤ -40°C`）TTL 冰晶习性命中，`cross_section.rs` 保留 8 位小数凝结物精度、补齐 Markov 云退出斜坡与 `custom_bearing` 方位差；加固 `derived_cache.rs` 升序气压校验、`ReadOutcome` 短路与干净旧目录回收，以及 `gfs_data.rs` / `desktop_sync.rs` 全经度 `[-180, 180]`、`ExactLegacyOnly`、实时取消与严格缺时次检测。
  **Security/release hardening & probe/sounding/cache contract fixes**: removes hardcoded `trycloudflare.com` URL and Bearer token from `.github/workflows/pages.yml`; enforces Android release signing for `workflow_dispatch` runs with non-empty `release_tag` in `.github/workflows/native-desktop.yml`; isolates shared-web report previews via `buildSandboxedReportHtml` (`<iframe sandbox="" referrerpolicy="no-referrer" srcdoc="...">` + CSP `script-src 'none'`). Fixes `probe/overlap.rs` boundary, non-finite `path_km`, and clear-air fast-path handling; extracts shared Buck saturation helpers so normalized cold EC cirrus (`T ≤ -40°C`) activates `"TTL cirrus (Woods 2018)"`; preserves 8-decimal condensate precision, Markov cloud exit ramps, and `custom_bearing` angular differences in `cross_section.rs`; hardens `derived_cache.rs` ascending `levels_hpa` validation, `ReadOutcome` short-circuiting, and clean legacy directory cleanup; and fixes full-longitude `[-180, 180]`, `CacheMatchPolicy::ExactLegacyOnly`, live cancellation, and strict missing-hour checks in `gfs_data.rs` / `desktop_sync.rs`.
- **Rust 引擎安全性、并发锁、HSD 临边帧与数据/HTTP 加固**：`national.rs` 对风场/运动/时间样本做边界钳制并使用饱和 `temporal_cache_key`，将 `BatchCancel::from_ref` 标记为 `unsafe fn` 并注明安全前提，统一 `CloudCompositor::composite_with_distance` 去相关调用，为单层太阳路径 AOD 补齐 `SOLAR_GLOW_ANGSTROM_550_TO_630_SCALE`，在 `Batch` 上快照 `solar_cloud_model` 并拦截非有限 `ErMarkov` 光学厚度。修复 `cancel_scope::with_shared_cancel` panic 死锁与退出 100 ms 空等；Windows/移动端 ecCodes 增加进程级 `ECCODES_GLOBAL_LOCK`；`desktop_runtime.rs` 全量切换锁毒化恢复 `try_lock_recover` 并补齐 `SOLAR_CLOUD_MODEL_LOCK` 与早退 watchdog 清理。Himawari HSD 临边场景在四角均在地球盘面内时保留原 4 角范围、否则回退 `17×17` 网格并输出成对 `(NaN, NaN)` 太空像元、按 `earth_count` 统计覆盖率。同步修复 `continents.rs` 区域合并、`ads.rs` 单调预算扣减、`native_data.rs` `/data/prune` 无条件路径校验与空 `.cache/` 壳迁移、`http.rs` 释放 `jobs` 锁后再 `.await` 与 RFC 3339 严格时间排序（`Z` vs `+00:00`）、`geos_fp`/`cache_retention` ASCII 守卫、`cams_data` 时间转换校验、`response_cache` TOCTOU 消除及 `tensor_bundle` 写入错误毒化。
  **Rust engine soundness, concurrency, HSD limb frames & data/HTTP hardening**: clamps wind/motion/time samples and uses saturating `temporal_cache_key` in `national.rs`, marks `BatchCancel::from_ref` as `unsafe fn` with safety comments, aligns `CloudCompositor::composite_with_distance` decorrelation, scales single-layer solar-path AOD by `SOLAR_GLOW_ANGSTROM_550_TO_630_SCALE`, snapshots `solar_cloud_model` on `Batch`, and guards non-finite `ErMarkov` `tau`. Eliminates the panic deadlock and 100 ms exit sleep in `cancel_scope::with_shared_cancel`; adds process-global `ECCODES_GLOBAL_LOCK` for Windows/mobile; switches `desktop_runtime.rs` to poison-safe `try_lock_recover` with `SOLAR_CLOUD_MODEL_LOCK` and watchdog cleanup on early returns. Supports Himawari HSD limb frames via exact 4-corner bounds when on-disk and a `17×17` grid fallback when off-disk, emitting paired `(NaN, NaN)` space pixels and computing coverage over `earth_count`. Also fixes `continents.rs` union, `ads.rs` monotonic budget subtraction, unconditional `/data/prune` path validation & empty `.cache/` shell migration, dropping `http.rs` `jobs` lock before `.await` plus chronological RFC 3339 sorting (`Z` vs `+00:00`), ASCII checks in `geos_fp`/`cache_retention`, checked conversion in `cams_data`, `response_cache` TOCTOU removal, and `tensor_bundle` error poisoning.
- **全平台客户端 P0/P1 修复**：Windows 端修复非打包 WinUI 3 语言文件回退（`L10n.cs`）、`CamKeyBox.PasswordChanged`、进程生命周期 `NativeLibrary` 缓存（避免 `Dispose` 卸载崩溃）、有限数值持久化及区域/结果 JSON 字段对齐；Shared Web 与 `map.html` 修复 tooltip HTML 转义、跨日界线轮廓拆分与拟合、RTL 拖拽宽度翻倍、`tick().then` 选点、恢复 `convective` 指标与 `aod` 布局、`storageHydrated` 守卫及 `task-history` 过期刷新状态覆盖；macOS 端修复 `engineBinary` 持久化、重连按钮接线、告警回调循环引用、提醒文案重复与对比视图显示；Android 端将审计启动参数限定于 `FLAG_DEBUGGABLE`、新增 `optCleanString` 避免 `"null"` 字面量、按 `task_forget` 能力门控删除按钮并分波拉取连接数据避免 HTTP 429；iOS 端按已保存服务器作用域读取 Keychain 令牌、补齐 `connectAttemptID` 与强制重连、修复取消后 RPC 远端取消与 `CancellationError` 红条误报，并完善区域视图签名哈希。
  **Multi-platform client P0/P1 fixes**: on Windows, fixes unpackaged WinUI 3 language persistence fallback (`L10n.cs`), `CamKeyBox.PasswordChanged`, process-lifetime `NativeLibrary` caching (removing unsafe `NativeLibrary.Free`), finite session/favorite checks, and result/regional JSON key alignment; on Shared Web & `map.html`, escapes tooltip HTML, splits/fits antimeridian outlines, fixes RTL drag width doubling, defers map picks with `tick().then`, restores `convective` metric & `aod` layout, guards settings persistence with `storageHydrated`, and prevents stale `task-history` refresh resets; on macOS, fixes `engineBinary` persistence, reconnect wiring, alert callback retain cycle, duplicated reminder copy, and comparison display; on Android, gates audit launch options on `FLAG_DEBUGGABLE`, adds `optCleanString` to avoid `"null"` literals, gates history delete on `"task_forget"` capability, and waves `connect()` fetches to avoid HTTP 429; on iOS, scopes Keychain tokens to the saved server URL, adds `connectAttemptID` and forced reconnect, sends uncancelled remote cancels while suppressing raw `CancellationError` banners, and hashes all cells/cities in regional signatures.
- **热路径性能与构建产物精简**：`engine/Cargo.toml` 移除未使用的 `staticlib` 目标（`engine-mobile` 保留供 iOS 静态嵌入），`engine` 与 `engine-mobile` 移除 `serde_json/arbitrary_precision`（消除全进程 `serde_json::Number` 堆字符串分配，`point_core.rs` 保持 `i64..=u64` 精确整数语义）；`ecmwf.rs` 在格点循环外预解析探空 `&[f32]` 切片并预分配缓冲；`grib.rs` 新增进程内 `DECODER_IDENTITY_CACHE` 缓存 `EcCodes::cache_identity()`；`desktop_hsd_motion.rs` 将 `MOTION_CACHE` 改为按 `(manifest, band_b13)` 内容键匹配（跨临时目录复用）并在 FFT 复用 `fft_scratch`（`process_with_scratch`）；`national.rs` 将 `FIRESKY_NATIVE_SOLAR_PATH_CLOUD_CACHE_ENTRIES` 提升至 `OnceLock` 并将 `SkyBuffers` 稠密缓存改为按需懒分配；清理 `probe/ray_trace.rs` 剩余 2 处 `dead_code` 告警（引擎编译 0 警告）；`http.rs` 支持 Unix `SIGTERM` 优雅退出，同步精简 `.dockerignore` 并修正 `Makefile` `--port 5173`。版本号同步升级至 `2.7.0`（Android `versionCode 52 → 53`，iOS `CURRENT_PROJECT_VERSION 50 → 51`）。
  **Hot-path performance & build slimming**: removes unused `staticlib` from `engine/Cargo.toml` (kept on `engine-mobile` for iOS) and drops `serde_json/arbitrary_precision` in both crates (eliminating per-number heap `String` allocations while preserving exact `i64..=u64` checks in `point_core.rs`); pre-resolves ECMWF sounding `&[f32]` slices outside the cell loop with pre-reserved buffers; memoizes `EcCodes::cache_identity()` per process via `DECODER_IDENTITY_CACHE`; keys `MOTION_CACHE` by `(manifest, band_b13)` content across temp directories and reuses `fft_scratch` via `process_with_scratch`; hoists `FIRESKY_NATIVE_SOLAR_PATH_CLOUD_CACHE_ENTRIES` into `OnceLock` and lazily allocates `SkyBuffers` dense caches; clears the last 2 `dead_code` warnings in `probe/ray_trace.rs` (0 engine warnings); adds Unix `SIGTERM` graceful shutdown in `http.rs`, trims `.dockerignore`, and fixes `Makefile` `--port 5173`. Bumps aligned versions to `2.7.0` (Android `versionCode 52 → 53`, iOS `CURRENT_PROJECT_VERSION 50 → 51`).

## v2.6.10 (2026-12-07)

- **US76 球面折射、上边缘统一与目标局部太阳几何**：用平滑单调的 US76 球面 Snell 查表（`-15°..90°`）替换 NOAA 分段多项式与 `-20.774 / tan(e)` 深暮光衰减尾，消除 `85°` 阶跃跳变；`astronomy::apparent_event_zenith` 统一到太阳上边缘定义（海平面 `90.8333°`），消除 `92 m` 导数折点；`ObserverGeometryTemplates` 与 `ensure_observer_geometry` 改用精确大圆距离与初始方位角；太阳入射腿通过地心（ECEF）太阳单位向量按目标 `(target_lat, target_lon)` 投影计算精确局部太阳仰角、局部折射与方位角（消除中高纬经线收敛横偏）；`national.rs` 与 `cross_section.rs` 的 RK2 平流第二步改用中点纬度 `cos(half_lat)`。
  **US76 grazing refraction, upper-limb alignment & target-local solar geometry**: replaces the NOAA piecewise polynomial and `-20.774 / tan(e)` tail with a smooth US76 spherical Snell lookup table (`-15°..90°`), eliminating the `85°` jump; aligns `astronomy::apparent_event_zenith` to the upper-limb definition (`90.8333°` at sea level) to remove the `92 m` derivative kink; upgrades observer geometry to exact Haversine great-circle distance and initial bearing; projects the 3D ECEF solar unit vector to each target cell for exact local solar elevation, refraction, and azimuth (eliminating mid/high-latitude meridian-convergence drift); and uses midpoint `cos(half_lat)` in the RK2 advection second step across `national.rs` and `cross_section.rs`.
- **云微物理光学厚度、固定自遮挡尺度与 GFS/EC 湿度基准统一**：`cloud.rs` 新增基于 $\beta_{\mathrm{ext}} = \frac{3}{2}\frac{\rho(p,T)\,q_{\mathrm{in\text{-}cloud}}}{\rho_p r_{\mathrm{eff}}}$ 与层厚 $\Delta z$ 的物理光学厚度计算及 ECMWF 混合相到液面 RH 归一化（`RhReference::MixedOrIce` → `Water`），`derivation.rs` 暴露 `derive_with_rh_reference` 统一 GFS 与 EC 高空薄卷云湿度基准；`national.rs` 将目标云自遮挡弦长固定为 `25 km` 物理参考尺度，消除网格分辨率依赖。
  **Cloud microphysics optical depth, resolution-independent self-shielding & unified EC/GFS RH**: adds physical optical depth $\tau = \beta_{\mathrm{ext}}\Delta z$ and ECMWF mixed-phase-to-water RH normalization (`RhReference`) in `cloud.rs`, exposes `derive_with_rh_reference` in `derivation.rs` to remove high-cirrus EC-vs-GFS RH bias, and fixes target cloud self-transmission to a `25 km` physical reference length in `national.rs` independent of grid spacing.
- **主光路 Ångström 缩放、高海拔负仰角视界与视线去相关合成**：主入射光路对 550 nm 气溶胶光学厚度应用 Ångström 550 → 630 nm 红光缩放（默认 $\alpha = 1.3$）；`ground_horizon_drop_for` 引入高海拔站点切距支持负仰角视界云海；`CloudCompositor` 新增 `composite_with_distance` 区分相邻相关重叠（`≤ 90 km`）与远距随机重叠过渡（去相关长度 `80 km`）；统一 `national.rs` 与 `cross_section.rs` 的共享有效地球半径常量 `EFFECTIVE_VISUAL_EARTH_RADIUS_KM = 7/6 R_E`。
  **Primary-path Ångström scaling, elevated negative-elevation horizon & decorrelated compositing**: scales primary solar-path 550 nm aerosol optical depth to 630 nm via Ångström $\alpha = 1.3$; adds elevated-station horizon tangent distance to `ground_horizon_drop_for` for negative-elevation views; adds `CloudCompositor::composite_with_distance` transitioning from correlated maximum overlap (`≤ 90 km`) to random overlap over `80 km`; and unifies `EFFECTIVE_VISUAL_EARTH_RADIUS_KM = 7/6 R_E` across `national.rs` and `cross_section.rs`.
- **光谱渲染增强、方位雷达物理裁剪与 HSD 卫星物理升级**：`glow_spectrum.rs` 补入 US76 掠地折射、300 DU 臭氧 Chappuis 吸收带（500–700 nm）、晴朗高空暮光散射分量与 5 量级对数-Reinhard 自适应曝光，使 `"紫红余晖"` 物理可达且 `e = -2°..-3°` 深暮光不再塌黑；`cross_section.rs` 的 16 方位云场雷达补齐视界地平线、径向地形遮挡与地影裁剪；Himawari HSD 模块新增 VZA 临边变暗/水汽连续体修正、静止卫星像元尺度雅可比、B07/B13/B15 Planck 辐射空间双线性插值及按 `lookup_time_utc` 定义运动 `age_minutes`。
  **Spectral rendering, azimuth radar clipping & HSD satellite physics**: adds US76 refraction, 300 DU ozone Chappuis absorption (500–700 nm), clean-air twilight diffuse sky blend, and 5-decade log-Reinhard adaptive exposure to `glow_spectrum.rs` (making Magenta Twilight reachable and `-2°..-3°` legible); adds horizon, radial-terrain, and Earth-shadow clipping to the 16-direction azimuth radar in `cross_section.rs`; and adds Himawari VZA limb-darkening correction, geostationary pixel-scale Jacobian, Planck radiance-space bilinear interpolation for B07/B13/B15, and `lookup_time_utc`-relative `age_minutes` across HSD retrieval/advection/motion.
- **离线物理基准套件与文档同步**：新增 `engine/tests/phase5_baseline.rs` 六场景离线回归基线套件，同步更新 `docs/PRINCIPLES.md` 与 `docs/PRINCIPLES.en.md` 口径。
  **Offline physics baseline suite & documentation sync**: adds the 6-scene offline regression harness `engine/tests/phase5_baseline.rs` and aligns `docs/PRINCIPLES.md` and `docs/PRINCIPLES.en.md` with the current engine implementation.
- **Phase 5 尾项补全与 HSD 运动估计修复**：`assessment.rs` 与 `rpc.rs` 按模型切换湿度基准（`Model::EcmwfBasic` → `RhReference::MixedOrIce`，`Model::Gfs` → `RhReference::Water`）；`national.rs` 新增实测 Ångström 指数（`angstrom_from_aod_440_865`、`angstrom_550_to_630_scale`）、位势高度气溶胶层高（`aerosol_level_heights_from_geopotential`）与云顶/云侧照度辅助函数（`cloud_top_side_illumination_fraction`）；HSD 运动估计接线目标坐标与 `lookup_time_utc` 帧龄校验（允许 `age_minutes >= 0`）、新增热红外云掩膜加权互相关（`thermal_cloud_mask_threshold` / `thermal_cloud_mask_weight`），并在 `strong` 质量下透出 `satellite_motion_speed_km_per_hour` 与 `satellite_motion_pixel_scale_km`。
  **Phase 5 tail items & HSD motion fixes**: switches `RhReference` per model in `assessment.rs` and `rpc.rs` (`MixedOrIce` for EC, `Water` for GFS); adds measured Ångström exponent (`angstrom_from_aod_440_865`, `angstrom_550_to_630_scale`), geopotential aerosol heights (`aerosol_level_heights_from_geopotential`), and elevated cloud-top/side illumination helpers (`cloud_top_side_illumination_fraction`) in `national.rs`; wires target coordinates and `lookup_time_utc` age checks (`age_minutes >= 0`) into HSD motion estimation, adds thermal IR cloud-mask weighted correlation (`thermal_cloud_mask_threshold` / `thermal_cloud_mask_weight`), and exposes `satellite_motion_speed_km_per_hour` and `satellite_motion_pixel_scale_km` when motion quality is `strong`.
- **全国原生光追五轮零近似优化（Waves 1–5）**：实现 16×16 地形块界与下界/顶点前置剪枝、`SharedTerrainCache` 行列 `sin_cos` 预计算、热点时间键部分保留与 `ReusableBatchCaches` 跨城市排行复用（`156/156` 键复用）；`CloudCompositor` SoA 拆分、`dist_mask` 冷格直写、相关快路径、`open_bounds` 快拒、`aarch64` NEON 4 路相交过滤与精确不动点 H↔V 矩形合并；`AerosolPathCache` 自顶向下后缀积分与双端点查询；25 路角网格打包 `#[repr(C)] AngularAccum` + 816 B 位图稀疏归约融合清零；`LocalObserverRowCache` 同行几何模板；`compact_results` 跳过 `ledger_cloud_compositor`（`FIRESKY_NATIVE_KEEP_VETO_LEDGER` 可恢复，`out[0..77]` 逐位一致）；以及区域序列化 `Value::take()` 零拷贝与单次 Receipt JSON 编码。在 `2026-12-07` 晚霞全国 GFS 基准（`36,685` 点 + `694` 城，macOS Apple M1 Max release）上，墙钟耗时由 `1061.88 s` 降至 `378.06 s`（`-64.40%`，`2.81×`），CPU 总耗时 `-63.11%`（`5011.58 s → 1848.79 s`），退休指令 `-60.03%`（`47.86T → 19.13T`），峰值 RSS `5.12 GiB`（`peak footprint 4.95 GiB`）；694 城排序与等级 `100%` 一致，`peak_quality_index` 最大差 `1.79e-6`（`overall_score` 最大差 `9.24e-8`，帧仅 `3 / 8,804,400` 字节差 1 LSB）。
  **Five waves of zero-approximation national raytracing optimizations (Waves 1–5)**: adds 16×16 terrain tile bounds and lower-bound/vertex pre-culling, precomputed `SharedTerrainCache` row/col trig, partial hot-key motion retention and cross-pass `ReusableBatchCaches` reuse into city ranking (`156/156` keys reused); SoA splitting, cold-cell direct writes via `dist_mask`, correlated fast paths, `open_bounds` fast-reject, `aarch64` NEON 4-wide intersection filtering, and exact fixed-point H↔V rectangle coalescing in `CloudCompositor`; top-down suffix-integral `AerosolPathCache` with pair optical-depth lookups; packed 25-field `#[repr(C)] AngularAccum` + 816 B bitmap sparse reduction with fused clearing; `LocalObserverRowCache` per-row geometry templates; `compact_results` veto-ledger compositor skip (`FIRESKY_NATIVE_KEEP_VETO_LEDGER` opt-out, bitwise identical `out[0..77]`); and zero-copy `Value::take()` / single-pass receipt encoding in regional serialization. On the `2026-12-07` dusk national GFS benchmark (`36,685` points + `694` cities, macOS Apple M1 Max release), wall time drops from `1061.88 s` to `378.06 s` (`-64.40%`, `2.81×`), total CPU drops `-63.11%` (`5011.58 s → 1848.79 s`), retired instructions drop `-60.03%` (`47.86T → 19.13T`), peak RSS is `5.12 GiB` (`4.95 GiB` peak footprint), with `100%` exact city ranking/level parity and `max_abs_diff = 1.79e-6` (`9.24e-8` on `overall_score`, `3 / 8,804,400` frame bytes by 1 LSB).
- **统一分级内存预算与实验性太阳光缓存**：新增 `NativeCacheMemoryPolicy` 与 `FIRESKY_NATIVE_MEMORY_LIMIT`（默认按宿主机物理内存分档并在 `> 12 GiB` 桌面端封顶 `6 GiB`，支持 `auto`/`system` 按 45% 物理内存缩放至 `2–24 GiB` 或显式 `M`/`G` 上限），按 `Minimal / Low / Balanced / High / Ultra` 五档统一约束 `SharedMotionCache`、`SharedSolarPath*` 与太阳光缓存预算（替代独立 `8 GiB` 默认路径样本上限）；新增默认关闭的实验性 `SharedSolarLightCache`（`FIRESKY_NATIVE_EXPERIMENTAL_SOLAR_LIGHT_CACHE=auto|consistent120|q<deg>`），采用 `112 B` 紧凑条目、自适应分片及 `hashbrown` 桶表 `1.6×` RSS 原子预留（`6 GiB` `Balanced` 档 `512 MiB` 上限下 `q0.10` 实测墙钟 `296.82 s`、峰值 RSS `5.22 GiB`、`Top 10` 城市排序一致）。
  **Unified tiered cache memory limits & experimental solar light cache**: adds `NativeCacheMemoryPolicy` and `FIRESKY_NATIVE_MEMORY_LIMIT` (defaulting by host RAM with a `6 GiB` cap above `12 GiB` RAM, or `auto`/`system` scaling at 45% of RAM clamped to `2–24 GiB`, plus explicit `M`/`G` sizes) across `Minimal / Low / Balanced / High / Ultra` tiers unifying `SharedMotionCache`, `SharedSolarPath*`, and solar light cache budgets (replacing the standalone `8 GiB` solar-path sample cap); adds opt-in experimental `SharedSolarLightCache` (`FIRESKY_NATIVE_EXPERIMENTAL_SOLAR_LIGHT_CACHE=auto|consistent120|q<deg>`, default off) with `112 B` compact entries, adaptive sharding, and atomic `1.6×` `hashbrown` backing-table accounting (`296.82 s` wall, `5.22 GiB` max RSS, exact Top 10 cities on 12-07 `q0.10` under the `512 MiB` `Balanced` cap).
- **桌面预测缓存寿命与剖面源失效修复**：移除桌面原生预测响应缓存的固定 `300 s` TTL 硬上限（`cache.max_age_seconds` 返回 `null`），保留输入指纹与源码身份校验；新增 `desktop_profiles::verify_cached_source`，当引用的剖面源过期或被淘汰时自动失效重算。
  **Desktop forecast cache lifetime & profile-source invalidation**: removes the fixed `300 s` TTL hard cap on desktop native forecast response caches (`cache.max_age_seconds` is now `null`) while keeping input-fingerprint and source-identity verification, and adds `desktop_profiles::verify_cached_source` to invalidate cached responses if referenced profile sources expire or are evicted.
- **CI 缓存加速与发布版本一致性加固**：在 GitHub Actions 中引入 `Swatinem/rust-cache@v2`、Docker Buildx GHA 层缓存及 `.github/actions/windows-eccodes` 依赖预热；对齐 `engine-mobile` 至 `2.6.10` 并修复 iOS Release `CURRENT_PROJECT_VERSION`（`49 → 50`），接入 `scripts/check_release_versions.py` 自动校验版本号、锁文件与 `CHANGELOG.md`。
  **CI build caching & release version consistency checks**: adds `Swatinem/rust-cache@v2`, Docker Buildx GHA layer caching, and `.github/actions/windows-eccodes` dependency warming; aligns `engine-mobile` to `2.6.10` and iOS Release `CURRENT_PROJECT_VERSION` (`49 → 50`), and enforces version, lockfile, and `CHANGELOG.md` parity in CI via `scripts/check_release_versions.py`.

## v2.6.9 (2026-12-07)

- **预测评分时间轴与本地云柱诊断修复**：保留无效样本占据的时间间隔，避免把分离的可烧时段拼接为连续事件窗口；本地云柱评分沿用原始完整时间轴，修复过滤样本后持续时间被缩短或放大的问题。无效样本不参与云量、亮度、峰值和 AOD 统计；已完成光追的云场不再重复施加代理挡光上限，代理评分的上限保持瞬时、事件与投影结果一致，并补齐独立回归测试。
  **Forecast time axis & local-column scoring fixes**: preserves invalid-sample intervals so separated burnable periods cannot be concatenated into one event window, and keeps the original axis for local-column scoring to prevent duration distortion after filtering. Excludes invalid samples from cloud, brightness, peak and AOD statistics, avoids applying the proxy blocker cap again to ray-traced fields, keeps proxy caps consistent across instant/event/projected scores, and adds independent regression coverage.
- **云层推导、高原低云与剖面一致性修复**：EC 基础场按地面气压对应的 sigma 层识别高原低云，并将高/中/低云族身份保存到派生缓存与剖面产物，供评分、观测点诊断和剖面复用；修复 400 hPa 云层缺少中层支持时的误分类，以及云层连接时云量或不透明度反而下降的问题。评分云柱与剖面共用聚合云量回退，补齐中低云剖面云量，并保留显式零云量与时间平均产品的语义。
  **Cloud derivation, highland low clouds & profile consistency**: uses surface-pressure sigma families for EC-basic highland clouds and persists resolved high/mid/low families through derived caches and profile bundles. Fixes unsupported 400 hPa middle-cloud classification and cloud amount/opacity drops when decks connect; shares aggregate fallback fractions between scoring columns and profiles while retaining explicit zero cover and time-averaged product semantics.
- **剖面插值与分云族平流修复**：在云区与晴空交界插值时保留有效云底、云顶和云族身份，避免云层几何塌缩；高、中、低云分别按对应风场追踪，并核验来源云族，拒绝不属于该平流分支的云量与凝结物，避免跨云族幽灵云。观测点诊断、光路剖面和方位观测雷达统一读取持久化云族。
  **Profile interpolation & family-aware advection**: preserves supported cloud boundaries and family identities across clear/cloudy edges, follows each family's own wind field, and rejects cloud fractions and condensates from non-owning advection streams. Observer diagnostics, cross-sections and azimuth diagnostics consume the persisted family assignments.
- **气溶胶光路、高低海拔归一化与光谱边界修复**：AOD 柱归一化排除地下压力层，并将最低消光层连续延伸到低海拔地面；GEOS-FP 在正 AOD 缺少可用三维消光时保留垂直支撑，避免高原上回退剖面消失。修复粗步长斜光路积分偏差、中层消光峰值遗漏插值边界、极端 AOD 比值溢出，以及非法波长、重复波长冲突和非有限散射角处理。
  **Aerosol paths, terrain-aware normalization & spectral boundaries**: excludes underground pressure levels from AOD normalization, extends the lowest extinction layer continuously to low terrain, and preserves vertical support when positive GEOS-FP AOD lacks usable 3D extinction. Fixes coarse slant-path integration, interpolated-boundary extinction peaks, extreme AOD-ratio overflow, and invalid or conflicting spectral inputs.
- **高纬度天文时刻、几何边界与趋势诊断修复**：修复跨 UTC 日期和高纬度单次日出/日落缺失时的事件选择，民用曙暮光缺失不再阻断仍存在的预测锚点，极昼样本不再强制有效；修复短日照交点搜索、云底 AGL/ASL 换算、近全球或跨极点半径取样，以及物理地平线外云量计入问题。云场时间插值保持云层几何与标量一致，演变趋势按真实时间排序，并在窗口边界排除不可烧样本的云量。
  **High-latitude solar events, geometry & trend diagnostics**: fixes UTC-date transitions, optional missing solar crossings, short-day root searches and polar-day validity masks. Corrects cloud-base AGL/ASL conversion, near-global/polar radius sampling and below-horizon cloud contributions; keeps temporal cloud geometry/scalars aligned, sorts evolution by timestamp, and excludes non-burnable cover from window crossings.
- **卫星实况反演、有效时刻与共享评分一致性修复**：分别保留 HSD 原始观测时刻与平流目标有效时刻，昼夜反演使用观测时刻；加固零重叠、零相关运动估计和观测内容变化后的缓存失效，修复四小时内衰减平流位移回退。低云检测排除地下层并累积受支持的分层概率，保留反演云相；共享评分优先使用候选云层材质，避免气溶胶重复衰减，并修正低云观测覆盖、太阳方向与光路几何边界。
  **Satellite retrieval times, motion & shared nowcast scoring**: separates HSD observation time from advected valid time and uses observation-time illumination during retrieval. Hardens zero-overlap/correlation motion estimation and content-based cache invalidation, keeps decayed displacement monotonic through four hours, excludes underground low-cloud evidence, combines supported layer probabilities and retains retrieved phase. Prioritizes candidate material quality, avoids duplicate aerosol attenuation, and fixes observed low-cloud footprint and solar/path geometry boundaries.
- **GRIB 缺失值与预报时效解码修复**：将无位图复杂打包中的缺失哨兵恢复为缺失值，并统一预报步长单位后再校验周期和时效，避免同一有效时刻因分钟/小时编码差异被误判；同步修正 EC 剖面和云相诊断中的数据源标识。
  **GRIB missing values & forecast-step decoding**: masks complex-packing missing sentinels even without a bitmap and normalizes forecast-step units before cycle/lead validation, preventing equivalent minute/hour encodings from being rejected. Corrects EC profile and phase provenance labels.
- **服务端 HTTP 作业锁外落盘、SSE 共享广播与 Web 端连接复用**：`http/desktop.rs` 将 `task.finish` 快照写盘与 SHA-256 移出全局作业互斥锁（通过 `finalizing` 状态保持与取消严格互斥），并在无 SSE 订阅者时跳过多 MB 终态 `Value` 克隆、有订阅者时共享 `Arc<SseBroadcast>` 预序列化文本；Web 端 `BrowserTransport.start()` 复用已建立的连接而不再每次 RPC 多发一次 `/desktop/status`，同时按 SSE 规范修正 `data:` 行单空格裁剪。
  **HTTP job off-lock finalization, shared SSE broadcast & Web connection reuse**: moves `task.finish` snapshot persistence and SHA-256 hashing out of the global `jobs` mutex in `http/desktop.rs` (using a `finalizing` guard to stay strictly race-free with `mark_cancel`), skips cloning multi-MB terminal payloads when no SSE subscribers are attached, and shares pre-serialized `Arc<SseBroadcast>` frames across subscribers; updates Web `BrowserTransport.start()` to reuse active connections instead of issuing `GET /desktop/status` on every RPC and aligns SSE `data:` leading-space stripping with the spec.
- **移动端远程传输层 SSE 分块解码、主线程减负与冷连接并发加固**：iOS `RemoteHttpTransport` 将逐字节 `URLSession.AsyncBytes` 解析升级为基于 `URLSessionDataDelegate` 的原生 `Data` 分块流，并在后台线程完成单次 JSON 解析与帧序列化，消除多 MB 区域结果在 `@MainActor` 主线程的二次解码卡顿，同时补齐 SSE `409 engine_exited` / `401` / `403` 快速失败；iOS 与 Android 双端在终态优先派发结果后异步触发 `/release`，消除结果展示前的额外 HTTP 往返延迟；Android `ensureInstanceId()` 补齐锁内双检，避免冷连接并发 RPC 触发多次重复串行 `/desktop/status`。
  **Mobile remote transport chunked SSE, off-MainActor decode & cold-connect hardening**: upgrades iOS `RemoteHttpTransport` from per-byte `AsyncBytes` to native `Data` chunk streaming via `URLSessionDataDelegate` with single-pass background JSON decode/frame encoding (eliminating multi-MB MainActor stalls) and fast-fail on SSE `409 engine_exited` / `401` / `403`; dispatches `/release` asynchronously after emitting terminal results on both iOS and Android; adds double-checked locking to Android `ensureInstanceId()` to deduplicate concurrent cold-connect `/desktop/status` calls.
- **后台数据同步与前台数据准备全面并发化**：将 `desktop_sync::run()` 由 `gfs → ec → cams` 串行循环升级为 `std::thread::scope` 跨源并发执行；同步将前台 `desktop_prepare` 的 `download_gfs` 升级为 4-worker 文件池并使模型（GFS/EC）与气溶胶（CAMS/GEOS-FP）下载并行重叠，显著缩短冷缓存同步与准备总耗时，同时保持聚合进度、手动优先让路与取消传播一致。
  **Concurrent background sync & foreground preparation**: upgrades `desktop_sync::run()` from serial `gfs → ec → cams` to concurrent `std::thread::scope` execution, and upgrades foreground `desktop_prepare` (`download_gfs` to 4-worker pool plus concurrent model + aerosol downloads) while preserving aggregate progress, manual-yield priority, and cross-branch cancellation.
- **HTTP/CLI 并发拉取、缓存清理降阶、任务历史终态缓存与 ADS 资产池复用**：`native_data::fetch` 升级为跨源并发 + GFS/EC 4-worker 文件池，`native_data::prune` 将 `.cams-*.lock` 目录扫描从每文件 O(N²) 降为每目录 O(1)；`task_history` 为不可变终态记录增加按文件签名校验的内存缓存并加固 `Task::drop` 锁毒化恢复；`ads` 复用进程级无凭证资产下载 HTTP 客户端。
  **Concurrent HTTP/CLI fetch, O(1) prune lock check, task-history terminal cache & ADS asset client reuse**: upgrades `native_data::fetch` to cross-source concurrency with 4-worker GFS/EC pools and lowers `native_data::prune` `.cams-*.lock` scanning from O(N²) to O(1) per directory; caches immutable terminal records in `task_history` by file signature and hardens `Task::drop` poison recovery; and reuses a process-wide credential-free asset HTTP client in `ads`.
- **缓存索引、库存并行扫描、预检与发布探测加固**：修复 `cams_cache` 中 `PROBES`/`ARC_CHECKS` 生产路径的 `Mutex` 锁毒化崩溃风险，并为 `longitude_runs` 增加有界内存缓存避免重复解码经度轴；`desktop_inventory::execute` 改为三源并行扫描并批量刷盘 `.cams-area-index-v1.json`；`desktop_preflight` 将模型网格轴计算外提到候选循环之外；`desktop_publications` 复用进程级 HTTP 客户端连接池。
  **Cache index, parallel inventory, preflight & publication probe hardening**: replaces remaining production `.lock().unwrap()` calls in `cams_cache` with poison-safe locking and caches `longitude_runs`; parallelizes `desktop_inventory::execute` across GFS/EC/CAMS with batched `.cams-area-index-v1.json` flushing; hoists model-grid axis computation out of the candidate loop in `desktop_preflight`; and reuses a shared HTTP client pool in `desktop_publications`.
- **GFS/EC 下载传输复用、sidecar 原子落盘与剖面零堆分配优化**：`gfs_data` 跨 worker 复用连接池并改为增量刷新父目录 Stamp 避免每文件全树遍历；`ecmwf_data` 复用进程级 HTTP 客户端与 1 MiB 读写缓冲、合并同小时 `pl`/`cloud`/`surface` 邻接 Range 请求，并修复落盘时先删旧 sidecar 的失败窗口；`cross_section` 消除 `layer_bounds`/`mean` 热路径临时 `Vec` 分配与冗余双遍扫描（输出逐比特一致）。
  **GFS/EC transport reuse, atomic sidecar persist & cross-section zero-alloc**: reuses HTTP connection pools in `gfs_data` and `ecmwf_data`, refreshes directory stamps incrementally in `gfs_data` instead of walking the full tree per file, reuses the 1 MiB copy buffer and coalesces same-hour `pl`/`cloud`/`surface` ranges in `ecmwf_data` while fixing premature sidecar deletion before bundle persist, and eliminates hot-path `Vec` allocations and redundant `layer_bounds` passes in `cross_section` (bitwise identical).
- **GEOS-FP HTTPS 分段缓存与 Windows 更新脚本加固**：`geos_fp_https` 改为并发拉取 2D AOD 与 3D EXT 文件、采用保留 HDF5 头页的 FIFO 页缓存并节流磁盘淘汰扫描（每写入 32 MiB 扫描一次）；修复 Windows `Updater.cs` 中 `apply.cmd` 进程 PID 子串误匹配与无限等待问题，并补充成功/中止路径下的更新 zip 清理。
  **GEOS-FP HTTPS range-cache & Windows updater hardening**: fetches 2D AOD and 3D EXT archives concurrently in `geos_fp_https`, replaces whole-cache clears with a header-pinned FIFO page cache, throttles range-cache eviction sweeps to every 32 MiB written, and fixes `Updater.cs` `apply.cmd` PID substring matching, 60 s wait timeout, and `.zip` cleanup.
- **macOS 原生更新器、本地服务与管道稳定性加固**：修复 `Updater.installArchive` 中 `defer` LIFO 顺序反转导致临时挂载点无法卸载清理的问题及取消更新检查误报失败的问题；消除 `LocalServerController.start` 重复并发终止旧进程的竞态，并为健康检查超时补充 `SIGKILL` 兜底；将 `EngineClient` JSONL 管道接收改为游标扫描批量回收。
  **macOS updater, local HTTP server & pipe hardening**: fixes reversed LIFO `defer` order in `Updater.installArchive` (preventing stale mountpoints) and cancellation handling in `checkForUpdates`; removes duplicate concurrent termination of prior server processes in `LocalServerController.start` and adds `SIGKILL` fallback on startup timeout; replaces per-line `Data` shifting in `EngineClient` stdout reading with cursor-based batch reclamation.
- **macOS 区域平滑热力图与卫星解码/平流无损性能优化**：常量化 `RegionalPalette` 色阶并展开 `RegionalMapLayers.buildSmoothOverlay` 双线性累加，消除每帧约 730 万次临时堆分配；为 `hsd_raw` 增加红外辐射定标 `u16` 懒加载 LUT 与静止轨道投影行列三角函数预计算；在 `desktop_hsd_advection` 中将行不变量外提并展开双线性四邻域热循环（所有输出与像素逐比特一致）。
  **Lossless macOS heatmap & satellite HSD decode/advection optimizations**: hoists `RegionalPalette` stops and unrolls `buildSmoothOverlay` bilinear accumulation to eliminate ~7.3M per-frame heap allocations; adds a lazy `u16` IR calibration LUT and separable row/col projection trig precomputation in `hsd_raw`; hoists row invariants and unrolls 4-corner bilinear loops in `desktop_hsd_advection` (bit-for-bit identical outputs).
- **引擎缓存清理、地形服务与 HTTP 锁毒化一致性修复**：消除 `cache_retention::satellite` 对 `raw` 目录的冗余全树遍历，并将 `cache_retention::apply` 地图引用扫描收敛至启用 `map_days` 时按需执行；模型缓存清理和手动删除共用按目录构建的 `SidecarIndex` 索引，`native_data::prune` 同步保护 `.geosfp-*.lock` 活跃锁；`location` 并发化 12 样本地形体积 `HEAD` 探测、节流批量地形下载进度并缓存 `timezone_manifest` 指纹；统一 `http/desktop.rs` 任务启动失败分支的互斥锁毒化恢复。
  **Cache retention, terrain service & HTTP mutex consistency**: skips redundant recursive walking of `himawari-hsd/raw` and defers report/snapshot map-reference scanning in `cache_retention::apply` until `map_days` is configured; shares a directory-based `SidecarIndex` across model retention and manual deletion while protecting active `.geosfp-*.lock` locks in `native_data::prune`; parallelizes 12-tile terrain `HEAD` size estimation, throttles bulk terrain download progress, and caches `timezone_manifest` identity in `location`; and unifies poisoned-mutex recovery in `http/desktop.rs`.

## v2.6.8 (2026-12-06)

- **消除区域城市排行重复计算与无效产物构建**：`regional()` 与 `city_ranking()` 通过 `SharedRegionalCache` 共享零拷贝映射气溶胶剖面（`Arc<Mapped>`）及已写入的 `profiles_XXX/` 清单；`ranking_only` 模式跳过丢弃的 `frames` 组装与 `cross_section_source.json` 写出，结果评分与置信度按位一致。
  **Eliminate redundant `city_ranking` work**: shares zero-copy mapped aerosol profiles (`Arc<Mapped>`) and written `profiles_XXX/` manifests from `regional()` into `city_ranking()` via `SharedRegionalCache`, and skips building discarded `frames` and `cross_section_source.json` in `ranking_only` mode while keeping scores and confidence bit-for-bit identical.
- **批量光追物理地平线前置过滤与协作取消**：多点批量评估预扫保守的批量最大云顶高度 `batch_max_cloud_top_m`，在查询云层平流缓存前跳过超过地球曲率物理可见地平线的远环格点（角天空输出按位一致，单点 `GROUND_VIEW` 保持不变）；为 `build_shared_wind_cache` / `build_shared_terrain_cache` 接入 `BatchCancel` 协作取消，并为 `OpticalCatalog::preload_parallel` 补齐实时预加载进度回调。
  **Batch physical-horizon pre-filter & cooperative cancellation**: pre-scans a conservative batch-wide `max_cloud_top_m` in multi-observer batch assessments to skip outer-ring cells beyond the curved-Earth horizon before querying motion cloud layers (bitwise identical on angular sky fields, single-point `GROUND_VIEW` unchanged); wires `BatchCancel` into `build_shared_wind_cache` and `build_shared_terrain_cache` and emits live preload progress from `OpticalCatalog::preload_parallel`.
- **Android / iOS 实时百分比进度对齐与引擎编译警告清零**：Android（`WorkbenchScreen.kt`）与 iOS（`PointWorkbenchView.swift` / `PreflightView.swift`）在进度条旁补齐等宽数字 `0–100%` 实时百分比读数；将 `firesky-engine` 仅测试辅助函数收敛至 `#[cfg(test)]`，清零全部 5 条 `dead_code` 警告并补充单元测试。
  **Mobile live `%` progress parity & zero engine warnings**: adds clamped `0–100%` tabular-digit readouts beside progress bars on Android and iOS, gates test-only helpers in `firesky-engine` with `#[cfg(test)]` to reach zero compiler warnings, and adds unit test coverage.
- **云柱推导零堆分配、多方位缓存内存预算修复与稀疏角度归约**：`derivation.rs` 与 `cloud_structure.rs` 将 `<= 16` 气压层（覆盖全量 GFS/EC 11 层）的逐网格中间 `Vec` 替换为栈上定长缓冲并预计算气压层对数表，原地写入剖面切片（消除约 69 次/格点堆分配，按位一致）；修复 `national.rs` 多方位太阳路径样本缓存 `bytes_per_node` 重复计入 `[SharedCloudLayerSample; 3]` 导致 1.5 GiB 预算内热点方位数减半的缺陷；`reduce_angular_fields` 在稀疏触及格点（`< 2048`）下原地升序排序并按触及索引归约，避免每次扫描全部 6480 角度单元（按位一致）。
  **Zero-allocation cloud derivation, solar-path cache budget fix & sparse angular reduction**: replaces per-cell `Vec` allocations in `derivation.rs` and `cloud_structure.rs` with stack-backed buffers (`<= 16` levels), precomputes grid-constant log-pressure tables, and writes profiles directly in place (~69 heap allocations/cell eliminated, bitwise identical); removes the duplicate `[SharedCloudLayerSample; 3]` term in `national.rs` `bytes_per_node` that halved cached multi-bearing solar paths within the 1.5 GiB budget; switches `reduce_angular_fields` to sorted sparse touched-index summation below 2048 cells (bitwise identical to full 6480-cell scan).
- **生产路径 `Mutex` 锁毒化与 `Drop` 二次崩溃加固**：将 `cams_data.rs`（含 `Slot::drop` 防止 unwind 时二次 panic 终止进程）、`http/desktop.rs`、`desktop_hsd.rs`、`desktop_hsd_retrieval.rs`、`desktop_hsd_motion.rs`、`gfs_data.rs`、`desktop_publications.rs` 与 `desktop_sync.rs` 中的生产 `Mutex::lock().unwrap()` 及 `wait_timeout(...).unwrap()` 统一加固为毒化恢复（`unwrap_or_else(|e| e.into_inner())`）。
  **Production `Mutex` poison & `Drop` double-panic hardening**: replaces production `.lock().unwrap()` and `wait_timeout(...).unwrap()` calls with poison-recovering `.unwrap_or_else(|e| e.into_inner())` across `cams_data.rs` (including `Slot::drop` to prevent double-panic process aborts), `http/desktop.rs`, `desktop_hsd.rs`, `desktop_hsd_retrieval.rs`, `desktop_hsd_motion.rs`, `gfs_data.rs`, `desktop_publications.rs`, and `desktop_sync.rs`.

## v2.6.7 (2026-12-06)

- **区域光追性能与内存优化**：在全天空 360° 评估中增加无损几何地平线前置剪枝（跳过近缘云顶仰角 `<= 0°` 的不可见远距云层太阳/回程光追，角天空诊断按位一致）并将反霞（`|Δazimuth| > 92.5°`）追踪半径限定在 400 km 内（保留 2.5° 边界余量防裁切前向半球）；将 21 组角网格缓冲区的清零与归约改为按触及索引稀疏执行（按位等价），共享太阳路径节点改为原地直接构造（预计算峰值临时内存下降约 70%）并接入取消响应。
  **Regional ray-tracing performance and memory**: adds lossless geometric horizon pre-culling (skipping sub-horizon cloud layers whose near-edge top elevation is `<= 0°`, verified bitwise-identical on angular sky fields), caps anti-solar (`|Δazimuth| > 92.5°`) tracing at 400 km with a 2.5° terminator margin, switches the 21 angular sky buffers to sparse generation-tracked reset and reduction (bitwise identical), and builds shared solar-path nodes directly in place (~70% lower peak temporary memory) with cooperative cancellation.
- **区域预测实时进度透明化**：引擎批量评估采用非阻塞进度锁按 0.5% 粒度回报子阶段与实时观测点计数（`completed/total`），重平衡区域预测进度权重（光追阶段占 `48%–85%`），为城市排行子阶段增加专属前缀文案，并在 macOS 区域页进度条旁补齐实时百分比与进度状态展示。
  **Live regional forecast progress**: reports structured sub-phases and live observer counts (`completed/total`) at 0.5% granularity with non-blocking progress locking, rebalances regional progress weights (`48%–85%` for ray-tracing), prefixes city-ranking subtask messages, and surfaces live percentage readouts alongside status text in the macOS Regional view.

## v2.6.6 (2026-12-06)

- **预测与缓存可靠性**：修复取消与任务完成之间的竞态、GFS 跨日界线拼接重复网格、缓存清理与下载锁竞争；优化区域批处理进度回报与云合成器惰性重置，并补充对应回归测试。
  **Forecast and cache reliability**: fixes cancellation/completion races, duplicate GFS grid columns when joining across the date line, and contention between cache pruning and downloads; adds batch assessment progress reporting and lazy cloud-compositor reset with regression coverage.
- **跨端传输与更新安全**：限制并优化 SSE 增量解析，完善更新包校验失败清理与 fail-closed 校验，并修正桌面、移动端的预检、历史任务切换、Docker 持久化卷和服务生命周期边界。
  **Cross-platform transport and update safety**: bounds and improves incremental SSE parsing, enforces fail-closed update checksum cleanup, and hardens preflight, task-history switching, Docker state persistence, and service lifecycle handling across clients.

## v2.6.5 (2026-12-05)

- **预测评分与云柱一致性**：修复全天入射遮挡重复扣分，恢复完整 360° 候选范围，并统一时间插值、压层云柱边界、剖面采样与评分诊断口径；缺失压层高度不再被当作海平面。
  **Forecast scoring and cloud-column consistency**: prevents double-counting incoming blockage, restores full 360° candidate coverage, and aligns time interpolation, pressure-layer boundaries, profile sampling, and scoring diagnostics; missing pressure heights are no longer treated as sea level.
- **来源时效与预检就绪**：修正 GEOS-FP 周期/目标时次验证和临时探测失败处理；修复重新检查、取消和迟到结果间的状态竞争，避免旧任务覆盖当前准备状态。
  **Source validity and preflight readiness**: corrects GEOS-FP cycle/valid-time checks and transient probe failure handling; prevents cancelled or late preflight results from overwriting current readiness.
- **实况能力与客户端明细**：卫星实况报告明确标识扇区代理评分范围，不再借用主预报的全天能力描述；同步桌面、移动和 Web 的评分明细与诊断展示。
  **Nowcast scope and client details**: labels satellite nowcast scoring as a sector proxy instead of implying all-day forecast coverage, and aligns scoring details and diagnostics across desktop, mobile, and Web.

## v2.6.4 (2026-12-04)

- **GEOS-FP 下载重试**：OPeNDAP 周期发现、下载与网络检测遇到临时错误时总共尝试 3 次，重试前分别等待 2 秒、5 秒，仍失败再回退同周期 HTTPS 文件归档；明确的 404 与取消保留原有行为。
  **GEOS-FP retries**: retries transient OPeNDAP request failures up to three attempts with 2s/5s backoff before same-cycle HTTPS archive fallback; preserves immediate unavailable-dataset handling and cancellation.
- **五端 EC 来源披露**：macOS、Windows、Web、iOS、Android 按报告实际来源区分分层云与旧 TCC 代理，完整展示凝结物、相态、地面天气否决等能力限制；缺失信息显示未记录，并保留实际气溶胶来源。
  **EC provenance across clients**: distinguishes layered clouds from legacy TCC proxies, preserves aerosol provenance, and exposes missing condensates, unknown phase and unavailable surface-weather veto inputs without inferring missing evidence.
- **构建残留清理**：增加持锁 Cargo debug 旧代次清理工具、预览与保留数量配置，保留代次内对象文件；采用行号级调试信息并补充清理及来源展示 CI。
  **Build cleanup**: adds lock-aware Cargo debug generation cleanup with dry-run and retention controls, preserves retained object files, uses line-table debug information, and adds cleanup/provenance CI coverage.

## v2.6.3 (2026-12-03)

- 修复单压力层高云在剖面中厚度为零、漏画及受光判定错误；返程云透过率使用受照部分代表高度。
- EC 当前预测预检识别旧 TCC-only 缓存，准备流程补齐 HCC/MCC/LCC；历史缓存仍支持带限制说明的离线回放。
- 未知相态不再固定猜测云属；保留极弱正光谱信号，并明确光谱、方位云场参考与地面可见性的区别。macOS 来源说明读取实际报告溯源。真实杭州数据复现和验证见 [EC_HANGZHOU_2026-12-03.zh-CN.md](docs/EC_HANGZHOU_2026-12-03.zh-CN.md)。
- **Web 与 macOS UI 对齐**：网页端统一稳定内容表面、工作台间距和页面卡片层级，补回主要云层与对流风险指标，并将云质、色彩和共享 AOD 的展示口径对齐桌面端。

## v2.6.2 (2026-12-02)

- **EC/GFS 云柱与观测点修复**：保留 EC fraction-only 高云的云量和未知凝结物语义，修正卷云分类及湿度厚度代理；300 hPa 稀疏支持改为逐格判断；前半球裁剪保留偏心观测点，零能见度正确触发地面天气否决，地形不可见云不再计入地面可烧诊断。
  **Cloud columns and observer diagnostics**: preserves authoritative EC cloud fractions and missing condensates, fixes isolated cirrus classification and humidity-based opacity, isolates sparse support by cell, retains off-center observer cells, and honors zero visibility and terrain eligibility.
- **卫星临近预报**：将诊断入射遮挡写入质量账本；近场低云惩罚按单柱、低层条件概率与覆盖面积计算；3.9 µm 低云证据区分昼夜；可用时读取 GFS 地表皮温，夜间缺皮温的低云反演要求独立证据；修复 FFT 负相关峰、平流边缘像元、最近像元搜索和周期边界微小负时间。
  **Satellite nowcasts**: connects incoming blockage to scoring, conditions low-cloud penalties on vertical probability and footprint area, separates day/night shortwave-IR evidence, uses available skin temperature with conservative nocturnal retrieval, and fixes motion, sampling, and time-boundary errors.
- **照明、剖面和数据边界**：修正太阳方位投影、远云气溶胶积分、地平线下直射透射率与缺湿度处理；剖面增加分云族风场平流及部分受照判定；光谱按球面指数大气积分并识别地影和零质量；修复日界线边缘、UTC+13/+14 太阳正午日期、高原 ASL 云体照明、历史 EC scda 流、预报时效 2t/2d 下载和 GEOS-FP 全零消光低层兜底。
  **Illumination, profiles and boundaries**: corrects directional solar rays, aerosol integration, missing humidity, advected cross-sections, partial illumination, spherical spectral paths, antimeridian edges, local solar dates, high-altitude ASL windows, historical EC streams, forecast surface fields, and the GEOS-FP fallback level.
- **已知数据限制**：EC Basic 不提供能见度和降水率，报告明确标注地面天气否决不可用；湿度厚度、夜间证据与光谱色彩仍属于代理诊断，未宣称完成观测精度标定。审计处理及验证范围见 [ENGINE_AUDIT_FIXES_2026-12-02.zh-CN.md](docs/ENGINE_AUDIT_FIXES_2026-12-02.zh-CN.md)。
  **Data limitations**: EC Basic surface-weather veto inputs remain unavailable and are explicitly reported. Proxy optics and satellite evidence are not observational calibration claims.

## v2.6.1 (2026-12-02)

- **ECMWF 分层云量（`hcc`/`mcc`/`lcc`）接入与 RH 门控垂直分配**：[ecmwf_data.rs](engine/src/ecmwf_data.rs) 扩展云场下载至 `tcc/hcc/mcc/lcc` 并保持对旧版仅 `tcc` 缓存离线兼容（[desktop_prepare.rs](engine/src/desktop_prepare.rs) 预检准备使用 `resolve` 避免强升离线缓存）；[ecmwf.rs](engine/src/ecmwf.rs) 移除旧加法涂抹公式，改为分层隔离与 RH 门控分配，消除干中层假云和本点假低云并保留 925 hPa 以下浅薄低云，补充回归测试并同步更新 [assessment.rs](engine/src/assessment.rs)、[ecmwf_service.rs](engine/src/ecmwf_service.rs) 与 [ecmwf_point.rs](engine/src/ecmwf_point.rs) 溯源说明。
  **ECMWF layer cloud ingestion (`hcc`/`mcc`/`lcc`) & RH-gated vertical allocation**: extends [ecmwf_data.rs](engine/src/ecmwf_data.rs) to download `tcc/hcc/mcc/lcc` while keeping legacy `tcc`-only bundles readable offline (using `resolve` in [desktop_prepare.rs](engine/src/desktop_prepare.rs)), replaces the additive proxy in [ecmwf.rs](engine/src/ecmwf.rs) with RH-gated, band-isolated vertical allocation (preserving sub-925 hPa shallow low clouds and preventing phantom dry-mid/low clouds), adds regression tests, and updates provenance in [assessment.rs](engine/src/assessment.rs), [ecmwf_service.rs](engine/src/ecmwf_service.rs), and [ecmwf_point.rs](engine/src/ecmwf_point.rs).
- **云遮挡计算链与剖面返程云透射修复**：新增 [cloud_compositor.rs](engine/src/native/cloud_compositor.rs) 按角元内真实矩形交集与 `amount × opacity` 光学覆盖进行前后合成，重构 [national.rs](engine/src/native/national.rs) 的太阳入射/观察者返程地形遍历、高纬与日界线及极区几何精度，并在 [cross_section.rs](engine/src/cross_section.rs) 新增 `observer_cloud_transmission` 与 `cloud_effective_coverage`（含 [national_occlusion_tests.rs](engine/src/native/national_occlusion_tests.rs)、审计记录 [CLOUD_OCCLUSION_AUDIT_2026-12-02.zh-CN.md](docs/CLOUD_OCCLUSION_AUDIT_2026-12-02.zh-CN.md) 与 [PRINCIPLES.md](docs/PRINCIPLES.md) 更新）。
  **Cloud occlusion chain & cross-section return-cloud transmission**: adds exact angular sub-bin compositing with `amount × opacity` optical coverage in [cloud_compositor.rs](engine/src/native/cloud_compositor.rs), fixes terrain traversal, high-latitude/dateline/polar geometry precision in [national.rs](engine/src/native/national.rs), publishes `observer_cloud_transmission` and `cloud_effective_coverage` in [cross_section.rs](engine/src/cross_section.rs), and adds 28 occlusion scenario tests plus audit documentation.
- **五端剖面云体浓淡与返程透过语义对齐**：Web、macOS、Windows、iOS、Android 同步消费 `cloud_effective_coverage` 与 `observer_cloud_transmission`，按距离采样点绘制真实云体浓淡、按入射×返程衰减理论受光候选高亮，并将气溶胶回程指标统一明确为「气溶胶回程 T」。
  **Cross-platform cross-section density & return-transmission parity**: updates Web, macOS, Windows, iOS, and Android to render per-column cloud density from `cloud_effective_coverage`, modulate sunlit candidate highlights by incident × observer return cloud transmission, and disambiguate aerosol return metrics as `Aerosol T` (`气溶胶回程 T`).

## v2.6.0 (2026-12-01)

- **DESIGN.md v2 全端视觉规范与可访问性统一（含 v2.5.3 修复）**：五端（Web、macOS、Windows、iOS、Android）统一 `success` / `warning` / `danger` / `coolAccent` 浅深双主题语义令牌与 3 条趋势图语义色（可烧占比、可烧比例、回程透过率），补齐等宽数字 `tnum`、6px 状态徽章、`>=10px` 最小字号与 `>=44px/48dp` 触控目标；全端可选中/复制错误文案并将「雷达有效光路风险」（`effective_path_blocking_risk`）与「光路阻塞风险」（`geometric_path_blocking_risk`）明确区分；修复 Web CSS `:global(...)` 与渐变 SVG ID 冲突。
  **Cross-platform DESIGN.md v2 & v2.5.3 polish**: aligns paired light/dark semantic tokens and chart series colors across Web, macOS, Windows, iOS, and Android, enforces tabular numerals, 6px status chips, `>=10px` minimum text, `>=44pt/48dp` touch targets, selectable error messages, clear naming for radar vs geometric path blocking risk, and Web dark-mode map CSS/SVG gradient ID fixes.
- **Web 端移动端导航、图表交互与预检状态同步**：[App.svelte](apps/shared-web/src/App.svelte) 在 `<=700px` 下升级为底部导航栏并保留离线恢复入口；[WorkbenchView.svelte](apps/shared-web/src/lib/views/WorkbenchView.svelte) 移除重复按钮、修复运行中切换源导致的误取消并支持 `EffectiveTargetDate` 在实况与单点之间保留自定义日期；[ForecastResults.svelte](apps/shared-web/src/lib/views/ForecastResults.svelte)、[UPlotChart.svelte](apps/shared-web/src/lib/views/UPlotChart.svelte) 与 [TaskHistoryView.svelte](apps/shared-web/src/lib/views/TaskHistoryView.svelte) 统一实况空态、点击联动曲线点、图表悬浮读数与任务历史菜单键盘可访问性。
  **Web mobile shell, charts & preflight fixes**: switches Web `<=700px` layout to a bottom navigation bar with visible reconnect banners, prevents active runs from being cancelled on source changes while preserving Point/Regional custom dates across Nowcast switches, adds interactive curve inspection and hover readouts, and fixes Task History markup/keyboard accessibility.
- **桌面端（macOS / Windows）工作流与详情对齐**：macOS（[FireSkyApp.swift](apps/macos/Sources/FireSkyNative/FireSkyApp.swift)、[Store.swift](apps/macos/Sources/FireSkyNative/Store.swift)、[ForecastMap.swift](apps/macos/Sources/FireSkyNative/ForecastMap.swift)、[TaskHistory.swift](apps/macos/Sources/FireSkyNative/TaskHistory.swift)）补齐快捷键、小地图滚轮透传修复、全量/同步筛选与预检/结果详情统一；Windows（[PreflightDialog.cs](apps/windows/FireSky/PreflightDialog.cs)、[MainWindow.History.cs](apps/windows/FireSky/MainWindow.History.cs)、[MainWindow.Settings.cs](apps/windows/FireSky/MainWindow.Settings.cs)、[MainWindow.Results.cs](apps/windows/FireSky/MainWindow.Results.cs)）接入行动摘要、快照恢复确认、语义状态徽章、`elapsed_ms`/`missing_cycles` 与 Sync/Retention 未保存指示，并修正 `L10n.cs` 重复键值。
  **macOS & Windows desktop workflow parity**: adds macOS menu shortcuts, mini-map scroll passthrough, unified Task History filters, and Windows Action Summary, snapshot restore confirmation, semantic status chips, sync cycle timing/missing-cycle badges, and Sync/Retention unsaved indicators.
- **移动端（iOS / Android）图表、地图选点与定位补齐**：iOS（[RegionalWorkbenchView.swift](apps/mobile-ios/FireSkyMobile/Views/RegionalWorkbenchView.swift)、[MapViews.swift](apps/mobile-ios/FireSkyMobile/Views/MapViews.swift)、[SettingsView.swift](apps/mobile-ios/FireSkyMobile/Views/SettingsView.swift)）补齐区域 `MKMapView` 热力图与吸底操作栏、配对后自动连接及后台同步 3s 轮询；Android（[WorkbenchScreen.kt](apps/mobile-android/app/src/main/java/com/firesky/mobile/ui/WorkbenchScreen.kt)、[ResultCards.kt](apps/mobile-android/app/src/main/java/com/firesky/mobile/ui/ResultCards.kt)、[NowcastSection.kt](apps/mobile-android/app/src/main/java/com/firesky/mobile/ui/NowcastSection.kt)、[HistoryScreen.kt](apps/mobile-android/app/src/main/java/com/firesky/mobile/ui/HistoryScreen.kt)、[SettingsScreen.kt](apps/mobile-android/app/src/main/java/com/firesky/mobile/ui/SettingsScreen.kt)）接入 `LocationManager` 实时定位、行动摘要与光影时间轴、Ratio 三线/AOD 子图、响应式 Hero 卡片、历史记录删除确认、数据设置锚点跳转、海拔来源选择与后台同步轮询。
  **iOS & Android charting, location & parity**: adds Regional `MKMapView` heatmap overlay and 3s sync polling on iOS, plus Android `LocationManager` GPS fixes, Action Summary + SkyTimeline, Ratio/AOD sub-charts, responsive Hero stacking, task-record deletion confirmation, settings anchor pills, elevation source selector, and 3s sync polling.

## v2.5.2 (2026-12-01)

- **Web 端同步服务端数据源配置与单点剖面坐标修复**：Web [App.svelte](apps/shared-web/src/App.svelte)、[settings-state.ts](apps/shared-web/src/lib/settings-state.ts) 与 [SettingsView.svelte](apps/shared-web/src/lib/views/SettingsView.svelte) 在连接引擎后自动读取服务端 `data_sync_settings` 与 `cams_credentials`，未手动覆盖时自动跟随服务端 AOD（CAMS / GEOS-FP）与 EC 下载源并在未配置 CAMS Token 时默认回落 GEOS-FP，同时提供一键「跟随服务端配置」按钮；修复 [profile-query.ts](apps/shared-web/src/lib/profile-query.ts) 未优先采用 `report.cross_section.observer` 冻结网格坐标导致中国区域 GFS 单点剖面查询报 `coordinates do not belong to this result` 的问题。
  **Web server source sync & point cross-section fix**: Web now fetches `data_sync_settings` and `cams_credentials` before enabling forecasts to adopt server-configured AOD (`cams`/`geos-fp`, falling back to `geos-fp` when CAMS is unconfigured) and EC sources unless manually overridden. "Follow server config" also clears overrides when values already match; reconnection clears stale server defaults. Fixed `profile-query.ts` to prefer snapped `report.cross_section.observer` coordinates (matching macOS/Windows), resolving `coordinates do not belong to this result` on China GFS point cross-sections.
- **GEOS-FP 后台同步晨昏窗过滤**：[desktop_sync.rs](engine/src/desktop_sync.rs) 新增 `geos_fp_sync_targets`，复用真实晨昏预测时间轴，保留 3 小时插值括号及额外一小时空间采样余量，跳过不需要的时刻；高纬区域或天文计算失败时保留全量，并增加全部预设区域、四季预测括号覆盖回归检查。中国等大范围锚点仍可能需要全部 41 个时刻，不保证下载量减少。
  **GEOS-FP twilight-window sync filtering**: reuses actual forecast timelines to retain three-hour interpolation brackets with an extra hour of spatial sampling margin; polar anchors and event failures retain full coverage. Seasonal regression checks cover every preset anchor. Broad anchors such as China can still require all 41 steps; filtering does not guarantee fewer downloads.
- **CAMS GRIB 时效解析兜底与引擎生产 `.unwrap()` 加固**：[cams_data.rs](engine/src/cams_data.rs) 的 `step()` 在 `stepRange` 与 `step` 均缺失时增加 `endStep` 整数键兜底（`0..=999`）；[geos_fp.rs](engine/src/geos_fp.rs)、[geos_fp_https.rs](engine/src/geos_fp_https.rs)、[http.rs](engine/src/http.rs) 与 [ecmwf_data.rs](engine/src/ecmwf_data.rs) 移除网络解析、坐标轴边界与并发 `Mutex` 锁路径上的高风险 `.unwrap()` 调用，避免上游异常或锁中毒跨 FFI/HTTP 触发崩溃。
  **CAMS `endStep` fallback & engine panic hardening**: adds a bounded `endStep` integer fallback to `cams_data::step()` and replaces risky production `.unwrap()` and `Mutex::lock().unwrap()` calls across `geos_fp.rs`, `geos_fp_https.rs`, `http.rs`, and `ecmwf_data.rs` with explicit error propagation and poison-safe locking.
- **五端后台同步 `live_progress` 状态展示对齐**：macOS [WorkbenchSettingsViews.swift](apps/macos/Sources/FireSkyNative/WorkbenchSettingsViews.swift) 在前台同步进行中时一并隐藏上一轮遗留的 `最近错误`、`缺周期` 与退避提示；Windows [MainWindow.Settings.cs](apps/windows/FireSky/MainWindow.Settings.cs)、iOS [SettingsView.swift](apps/mobile-ios/FireSkyMobile/Views/SettingsView.swift) 与 Android [SettingsScreen.kt](apps/mobile-android/app/src/main/java/com/firesky/mobile/ui/SettingsScreen.kt) 全面接入跨进程 `live_progress` 进度与状态文案展示。
  **Cross-client `live_progress` sync parity**: hides stale errors, missing-cycle badges, and cooldown notices on macOS during foreground sync, and surfaces cross-process `live_progress` percentages and status messages across Windows, iOS, and Android Settings.
- **PR CI Windows 编译门禁、macOS 视图模块化与仓库清理**：[.github/workflows/ci.yml](.github/workflows/ci.yml) 新增按路径触发的 `windows-build` PR 编译门禁；拆分 macOS [WorkbenchResultsViews.swift](apps/macos/Sources/FireSkyNative/WorkbenchResultsViews.swift)（4,198 → 2,345 行）为独立的 [WorkbenchSpectralRadarViews.swift](apps/macos/Sources/FireSkyNative/WorkbenchSpectralRadarViews.swift) 与 [WorkbenchCrossSectionViews.swift](apps/macos/Sources/FireSkyNative/WorkbenchCrossSectionViews.swift)；移除已退役 Python 栈遗留的 `uv.lock` 并在 `.gitignore` 忽略本地测试与文档生成产物。
  **Windows PR CI gate, macOS modularization & repo hygiene**: adds a path-gated `windows-build` job on `windows-2022` in `.github/workflows/ci.yml`, splits `WorkbenchResultsViews.swift` into dedicated Spectral/Radar and Cross-Section modules, removes obsolete `uv.lock`, and ignores local Playwright/UI-catalog outputs.

## v2.5.1 (2026-12-01)

- **GEOS-FP 下载减量与回退**：优先通过 HTTPS OPeNDAP 在服务端裁剪，失败后回退到同一周期、同一有效时刻的 HTTPS 文件归档；保留七组分与 11 层输出校验，取消和进度回调失败不触发备用下载。归档压缩块增加按 URL、强 ETag、文件长度隔离的 SHA-256 校验磁盘缓存，最多 1 GiB，跨区域复用并自动淘汰旧块。
  **GEOS-FP downloads**: prefers server-side OPeNDAP subsets over HTTPS, with same-cycle, same-valid-time archive fallback, unchanged optical validation, cancellation preservation, and a bounded 1 GiB identity-checked persistent range cache.
- **单点与实况布局**：macOS 与 Web 参数栏统一加宽至 310px，增大面板留白、字段间距和地图高度；两个工作流同时生效。
  **Point and nowcast layout**: widens both macOS and Web control rails to 310px with more space between fields and larger maps.
- **准备窗口**：Web 单点、区域与实况共用分阶段准备窗口，移除检查时的大面积空白、重复状态和无关禁用操作，保留显式下载、预测及周期确认；修复完成后残留下载进度。macOS 单点与实况准备窗口同步优化间距、状态及操作显示。
  **Preparation dialogs**: improves all Web forecast modes and shared macOS point/nowcast preparation, showing relevant actions per phase, retaining explicit confirmation, and clearing stale progress after completion.

## v2.5.0 (2026-11-30)

- **CAMS 同步周期回退**：ADS 明确报告周期零字段时，最多尝试三个周期并保留精确有效时刻与整周期完整性检查；同步记录和显示实际数据周期，混合周期不阻止后续升级。鉴权、拒绝及其他任务失败不触发周期回退。
  **CAMS cycle fallback**: tries at most three cycles only when ADS explicitly reports zero archived fields, preserving exact valid times and full-cycle checks; records and displays actual file cycles so mixed or older cycles still upgrade later. Authentication, rejection and unrelated job failures do not trigger cycle fallback.
- **玻璃材质降级**：遵循系统减少透明度设置；不支持背景模糊的浏览器使用浅深色实底。
  **Glass fallback**: honors reduced transparency and uses opaque light/dark surfaces when backdrop blur is unsupported.
- **Web 四页移植**：按当前 macOS 实现迁移区域单地图工作流、原生质量色标与缺测保留插值，补齐卫星实况摘要及云况/运动/雷达指标；数据管理采用地形、周期与缓存清单，历史增加分页与恢复确认，统一浅深色玻璃表面。远程文件管理仍遵循服务端只读边界。
  **Four-page Web port**: follows current macOS regional controls, palette and missing-safe interpolation, satellite summary and metric groups, terrain/cycle/cache inventory, paginated history and restore confirmation, with light/dark glass surfaces and existing remote management boundaries.
- **GEOS-FP 发布完整性与跨域配置**：最新发布周期须连续覆盖 120 小时，跳过仍在上传或中间缺文件的周期；macOS 跨域来源输入自动去除 URL 路径、查询和片段。
  **Publication completeness and origins**: requires contiguous 120-hour GEOS-FP coverage before advertising a cycle, and strips paths, queries and fragments from macOS Web origin entries.
- **Web 工作台对齐当前 macOS**：统一紧凑导航、274px 参数栏、底部预测操作、浅深色玻璃材质和首次预测入口；结果采用三个分析标签及独立诊断窗口，修正观测时区、跨午夜摄影窗口和最佳时刻倒计时。
  **Web workbench alignment**: matches the current macOS navigation, parameter rail, forecast actions, light/dark glass surfaces and first-forecast entry; adds three analysis tabs with separate diagnostics and timezone-aware photography timelines.
- **完整工作流与历史恢复**：运行中可进入设置、库存和历史并返回或取消预测；历史加载冻结结果、恢复原始参数并打开完整报告，无需重新计算。下载探测与同步状态移入设置数据分类，切换分类或页面保留正在执行的探测。
  **Workflow continuity and history**: keeps running forecasts accessible across management pages; restores immutable historical results and original parameters without computation, and preserves download probes across navigation.
- **Web 远程默认配置与可访问性**：Pages 预置公开 HTTPS 服务与公共访问令牌，允许浏览器覆盖及恢复默认值；自定义服务不继承默认令牌。完善键盘分类切换、只读服务配置、紧凑地图版权及连接失败布局，更新 OpenFreeMap/WebGL 与响应式回归覆盖。
  **Remote defaults and accessibility**: provides public Pages connection defaults with user overrides, isolates credentials for custom servers, improves keyboard navigation and read-only server settings, and refreshes OpenFreeMap/WebGL and responsive coverage.
- **Docker 发布检查修复**：冒烟脚本接受生产页面的品牌副标题，继续校验真实 JavaScript 与 Rust HTTP 身份，避免将正常 SPA 误报为缺失。
  **Docker release smoke**: accepts the production branded page title while retaining JavaScript and Rust HTTP identity checks.

## v2.4.1 (2026-11-30)

- **Web 端视觉对齐与体验升级**：1:1 移植原生立体火烧云品牌图标 `FireSkyMark` 与矢量 Favicon，对齐原生 Design System v2 双主题配色、环境光渐变与玻璃拟态表面；将「Rust 服务与远端连接」置顶并新增顶栏状态胶囊，「解析配对」验证通过后自动保存至 `localStorage` 并重连；默认地图底图统一切换为免 Key 的 OpenStreetMap（OpenFreeMap 矢量底图）并移除天地图 Key 配置项。
  **Web UI parity & UX polish**: ported the sculpted `FireSkyMark` brand logo and SVG favicon, aligned light/dark Design System v2 surfaces, moved Remote Server pairing to the top of Settings with a topbar status pill and auto-save on verified pairing, and switched default maps to zero-key OpenStreetMap (OpenFreeMap) while removing Tianditu key setup.
- **macOS `SkyTimeline` 修复与全端摄影时段补齐**：修复 macOS `SkyTimeline` 直接解析原始 ISO8601 字符串导致渐变时间条和倒计时不渲染的问题，并按报告 `target_date` 锚定基准日期；补齐 macOS 摘要导出、卫星实况诊断、macOS/Android 任务历史详情及 iOS/Android 离线模拟数据的金色/蓝调时刻支持；同步 `engine-mobile` 版本号。
  **macOS `SkyTimeline` fix & light-window coverage**: fixed `SkyTimeline` ISO8601 parsing and `target_date` anchoring on macOS, added Golden/Blue Hour display to macOS text export, nowcast diagnostics, macOS/Android task history details, and iOS/Android mock transports, and synchronized `engine-mobile` crate versioning.

## v2.4.0 (2026-11-30)

- **GEOS-FP HTTPS 恢复**：默认改用 NASA HTTPS NetCDF4 归档，通过带身份校验和重试的 Range 请求读取 AOD 与 11 层消光廓线，保留 FSOPT 缓存与自定义 OPeNDAP 兼容路径。完整廓线仍需传输较大的全球压缩块，首次下载可能耗时数分钟。
  **GEOS-FP HTTPS recovery**: reads NASA NetCDF4 archives through validated, retryable HTTP ranges while retaining FSOPT caching and custom OPeNDAP compatibility. Global compressed chunks still make first profile downloads substantial.
- **摄影时段与多端显示**：引擎新增黄金/蓝调时段，macOS、Windows、iOS、Android 与 Web 展示对应时间；修正南/西半球经纬度方向及 Windows 数组摘要显示。
  **Photography windows and client fixes**: adds golden/blue-hour times across clients, corrects southern/western coordinates, and renders array summaries on Windows.
- **预检与更新器**：桌面端支持下载后自动预测及气溶胶源失败后切换重查，显示本地/最新周期；macOS 更新重启接力提前启动，清理阻塞时由独立退出兜底保障重启；实况气溶胶下载响应取消。
  **Preflight and updater**: adds automatic forecasting after preparation, source switching and cycle labels; hardens macOS relaunch against blocked cleanup and propagates nowcast aerosol cancellation.
- **Web 远程连接**：新增服务器/令牌与配对链接设置、严格来源白名单 CORS 和静态 Pages 构建；修复连接切换任务隔离、远程报告弹窗处理及 Rust/Web 构建错误。
  **Remote Web access**: adds server/token pairing, explicit-origin CORS and Pages builds; fixes connection isolation, report popup handling, and Rust/Web compilation.

## v2.3.0 (2026-11-29)

全栈稳定性与边界缺陷专项修复：覆盖 Rust 引擎取消/锁隔离/跨日期变更线/Windows 原子替换、GEOS-FP 与 EC 镜像缓存复用、后台同步源实时生效，以及 macOS/Windows/Android/iOS/Web 客户端修复。
Comprehensive stability and edge-case bugfix release across the Rust engine (cancellation, lock safety, antimeridian handling, Windows atomic writes, GEOS-FP/EC mirror caching, live sync-source updates) and macOS/Windows/Android/iOS/Web clients.

- **引擎取消、性能与跨平台加固**：修复 `native_data::fetch`、`gfs_data::download` 与 `ecmwf_data` 重试退避不可取消问题；将 `desktop_sync::ManualYieldGuard` 改为 `Condvar` 唤醒，消除每次手动准备/预报结束最多 1 秒的额外阻塞；修复 Windows 下 `html_report::host_generated_label` 无条件报错及 `response_cache` 覆盖 `index.json` 触发 `AlreadyExists` 的问题；加固删除/保留锁、路径校验与看门狗错误保留。
  **Engine cancellation, latency & Windows hardening**: wired cancellation through `native_data::fetch`, `gfs_data`, and `ecmwf_data` retry backoffs; replaced the 1-second sleep in `ManualYieldGuard` with a `Condvar` to eliminate tail latency on manual runs; fixed Windows `html_report` UTC timestamp fallback and atomic `response_cache` index replacement via `tempfile::persist`; hardened delete/retention locks and stall-timeout reporting.
- **GEOS-FP、EC 镜像与物理边界修复**：切换 EC open-data 镜像不再失效已有缓存或同步指纹，`desktop_publications` 仅探测所选镜像；`cams_cache` 保留 `180.0°` 接缝经度复用；`geos_fp` 支持提前收敛、容忍旧周期瞬时 503 并在 DAS 扫描阶段响应取消与超时；`radar` 修正晴空覆盖像素分母，`desktop_preflight` 按 `(valid_time, sibling_key)` 去重，`alert_rules` 优先用 `chrono_tz` 计算本地日期，`ecmwf_plan` 将 `aerosol_source` 纳入响应缓存键。
  **GEOS-FP, EC mirror & physics boundary fixes**: kept EC cache and sync fingerprints stable across open-data mirrors while isolating publication probes; preserved the `180.0°` seam in `cams_cache`; added early-stop, transient-error tolerance, and cancellable DAS scanning in `geos_fp`; fixed clear-air denominators in `radar`, sibling dedup keys in `desktop_preflight`, IANA timezone handling in `alert_rules`, and `aerosol_source` in `ecmwf_plan` cache keys.
- **桌面与移动端修复**：修改 CAMS / GEOS-FP 与 EC 下载源时实时同步至后台同步助手；修复 macOS 同步助手汇总计数与单数 `error` 字段解析、`saveCAMSKey` 探测行重置及更新重启；修复 Windows `OnSearch` 透传 `elevation_source`、FFI 取消等待与更新 zip 句柄关闭；修复 Android / iOS / macOS 任务历史详情按数组读取 `summary` 摘要，以及移动端 `EngineClient` 取消与共享 Web 视图问题。
  **Desktop & mobile fixes**: synced aerosol/EC source changes live to the background sync helper; fixed macOS sync-helper summary counts/errors, `saveCAMSKey` probe reset, and updater relaunch; fixed Windows `OnSearch` `elevation_source` passthrough, FFI cancel join, and zip close before delete; fixed array-typed `summary` rendering in Android/iOS/macOS task history details plus mobile `EngineClient` cancellation and shared-web issues.

## v2.2.0 (2026-11-28)

以 macOS 与 iOS 分别作为桌面和移动 UI 基准，完成 Windows/Android 原生界面对齐；刷新单点、区域、实况、历史、数据和设置工作流，并补充大气剖面云层路径诊断显示。
Aligns the native Windows UI with macOS and Android with iOS; refreshes point, regional, nowcast, history, data and settings workflows, and exposes additional cloud-path diagnostics in atmospheric profiles.

- **Windows 与 Android 跨端 UI 对齐**：统一信息层级、状态含义、主要操作顺序与深浅主题；Windows 保留 WinUI 键盘/桌面习惯，Android 保留 Compose 触控导航，并覆盖窄布局与大字可用性。
  **Windows and Android UI alignment**: harmonizes information hierarchy, status meaning, primary action order and light/dark themes while keeping WinUI desktop conventions and Compose touch navigation, including narrow layouts and large-text usability.
- **macOS 与 iOS 工作台和结果视图整理**：优化单点、区域、卫星实况、任务历史、数据管理、设置及预检/错误状态的可读性与操作路径，保留 GFS/EC 独立结果、缺测和失败语义。
  **macOS and iOS workbench/results refinement**: improves point, regional, satellite-nowcast, task-history, data-management, settings and preflight/error workflows while preserving independent GFS/EC results and explicit missing/failure states.
- **共享大气剖面诊断补充**：[cross_section.rs](engine/src/cross_section.rs) 输出逐层日照比例和沿太阳方向的云路径透过率；[ecmwf_point.rs](engine/src/ecmwf_point.rs) 补充可供统一界面展示的云层几何字段。
  **Shared atmospheric-profile diagnostics**: [cross_section.rs](engine/src/cross_section.rs) now returns per-layer sunlit fractions and solar-direction cloud-path transmission; [ecmwf_point.rs](engine/src/ecmwf_point.rs) adds cloud geometry fields for consistent UI presentation.
- **共享引擎边界修复**：修正 CAMS 跨日期变更经度边界列映射，以及目标云层日照窗口中云顶低于云底时的高度单位计算，并新增回归测试。
  **Shared engine boundary fixes**: corrects CAMS antimeridian boundary-column mapping and altitude-unit handling when a target cloud top is below its base in solar-window calculations, with regression coverage.
- **时段评分与卫星实况边界校正**：统一缺步时间窗的评分因子，校正卫星实况评分上限、地平线下 bin 0 投影和国家网格 `local_columns` 标志。
  **Time-window scoring and satellite-nowcast boundary corrections**: normalizes score factors across gapped windows and corrects the nowcast score ceiling, below-horizon bin 0 projection, and national-grid `local_columns` flag.
- **Android 异步恢复竞态修复**：恢复旧任务期间若用户主动切换模式，延迟到达的恢复结果不再覆盖用户选择。
  **Android async-restore race fix**: a late task restore no longer overrides a mode selected by the user while restoration is in flight.

## v2.1.1 (2026-11-27)

修复区域预测（GEOS-FP）预检与准备时间窗不一致、准备阶段旧周期未升级/丢失发布核验问题，并配置 **GitHub Actions Android 正式发布固定签名**（消除后续升级签名冲突）。
Fixed regional forecast (`check` vs `prepare`) terrain/window mismatch for GEOS-FP, cycle upgrades & post-prepare publication verification retention, unverified status display on macOS/iOS, and configured deterministic **Android Release APK signing in GitHub Actions**.

- **区域预测 `check` / `prepare` 地形与时间窗对齐**：[desktop_context.rs](engine/src/desktop_context.rs) 去掉 `!input.fast` 限制，使首次只读预检同样复用本地缓存地形（冷缓存毫秒回退），消除区域 GEOS-FP 前后多扩 `±2h` 虚报缺失时次的问题。
  Removed the `!input.fast` gate in [desktop_context.rs](engine/src/desktop_context.rs) so `check` also samples locally cached terrain read-only, preventing spurious `±2h` GEOS-FP missing-valid-time reports in regional forecasts.
- **更新周期升级、核验保留与 GEOS-FP 边界修复**：[desktop_runtime.rs](engine/src/desktop_runtime.rs) 在 `prepare` 前注入最新已核验周期提示（`_cams_refresh_cycle` / `_gfs_cycle_override`）、将 `publications` 超时从 `2.0s` 放宽至 `6.0s` 并在准备完成后保留核验结果；[geos_fp.rs](engine/src/geos_fp.rs) 放宽跨刷新周期边界筛选，[desktop_sync.rs](engine/src/desktop_sync.rs) 将后台同步 GEOS-FP 外扩边距对齐至 `0.6°`。
  Added pre-prepare cycle refresh promotion (`_cams_refresh_cycle` and `_gfs_cycle_override`), increased `publications` probe timeout to `6.0s` while preserving verified status after `prepare` in [desktop_runtime.rs](engine/src/desktop_runtime.rs), fixed cross-boundary `refresh_before` target selection in [geos_fp.rs](engine/src/geos_fp.rs), and aligned `geos_fp_sync_areas` `0.6°` padding in [desktop_sync.rs](engine/src/desktop_sync.rs).
- **macOS / iOS「待核验」状态修正与 Android CI 固定正式签名**：修正 macOS 与 iOS 预检卡片在未核验时误标「可更新」为「待核验 / Unverified」；[.github/workflows/native-desktop.yml](.github/workflows/native-desktop.yml) 改为基于仓库 Secrets 构建固定正式签名 `assembleRelease`（含 `apksigner` 校验），后续版本内更新不再签名冲突（先前装过随机 debug 签名旧包的用户首次需先卸载重装一次）。
  Fixed unverified dataset status labels (`Unverified` / `待核验`) across macOS & iOS UIs, and updated [.github/workflows/native-desktop.yml](.github/workflows/native-desktop.yml) to build signed release APKs (`assembleRelease` + `apksigner` verification) with the persistent release keystore so future updates never hit signing conflicts.

## v2.1.0 (2026-11-26)

新增 **NASA GEOS-FP OPeNDAP 免密钥气溶胶数据源**、全平台 **「AOD 数据来源」** 切换与 **Android 应用内版本更新检查与安装器**。
Added zero-key **NASA GEOS-FP OPeNDAP** aerosol data source, unified **AOD Data Source** switching across all clients, and **Android in-app GitHub Releases updater & APK installer**.

- **NASA GEOS-FP OPeNDAP 免密钥气溶胶数据源**：[geos_fp.rs](engine/src/geos_fp.rs) 实现纯 Rust DAP2 格网解析与 SHA-256 校验的 `.fsopt` 紧凑缓存（`totexttau` 550nm AOD + `inst3_3d_ext_Np` 七组分 3D 消光廓线），与 [cams_cache.rs](engine/src/cams_cache.rs)、[cams_data.rs](engine/src/cams_data.rs) 及全链路预检/准备/探测/同步/评估/实况模块集成；严格隔离 CAMS `.grib` 与 GEOS-FP `.fsopt` 缓存并在结果中如实标注 `"geos-fp"` 来源。
  Added [geos_fp.rs](engine/src/geos_fp.rs) pure-Rust OPeNDAP DAP2 client and SHA-256-verified `.fsopt` codec (`totexttau` 550nm AOD + 7-species `inst3_3d_ext_Np` extinction profiles), wired through [cams_cache.rs](engine/src/cams_cache.rs), [cams_data.rs](engine/src/cams_data.rs), preflight, prepare, probes, background sync, nowcast, and forecast assessment with strict cache isolation and honest `"geos-fp"` provenance.
- **全端统一「AOD 数据来源」切换（CAMS ADS / NASA GEOS-FP）**：macOS、Shared Web、Windows、iOS 与 Android 均可在设置中切换 AOD 数据来源，选用 GEOS-FP 时自动免除 CAMS Key 提醒并在预检/探测/结果卡直观标注。
  Added a unified **"AOD Data Source"** selector (`CAMS · Copernicus ADS` / `NASA GEOS-FP (No key required)`) across macOS, Shared Web, Windows, iOS, and Android, suppressing unnecessary CAMS token prompts and labeling GEOS-FP honestly in probes, preflight, and AOD cards.
- **Android 应用内版本更新检查与校验安装**：新增 [AppUpdater.kt](apps/mobile-android/app/src/main/java/com/firesky/mobile/store/AppUpdater.kt)、[file_paths.xml](apps/mobile-android/app/src/main/res/xml/file_paths.xml) 及 [AndroidManifest.xml](apps/mobile-android/app/src/main/AndroidManifest.xml) 安装权限配置，支持 GitHub Releases API 检查（403/429 自动跳转页面重定向回退）、`SHA256SUMS.txt` 校验、私有缓存流式下载与拉起系统安装（及浏览器下载备选）。
  Added [AppUpdater.kt](apps/mobile-android/app/src/main/java/com/firesky/mobile/store/AppUpdater.kt), [file_paths.xml](apps/mobile-android/app/src/main/res/xml/file_paths.xml), and [AndroidManifest.xml](apps/mobile-android/app/src/main/AndroidManifest.xml) `FileProvider`/`REQUEST_INSTALL_PACKAGES` integration supporting automatic & manual update checks, 403/429 redirect fallback, SHA-256 verification, in-app APK installation, and browser download fallback.

## v2.0.3 (2026-11-26)

macOS 应用更新/退出时 8765 端口同步停服与孤儿回收、雷达 Top-3 排版精修及设置页与工作台全套 UI Test 视觉复验。
macOS port 8765 synchronous stop and orphan reclamation across app updates/quits, Top-3 radar label alignment polish, and full UI snapshot visual verification across Workbench & Settings.

- **修复更新或退出时 8765 本地服务未停掉的问题**：[LocalServerController.swift](apps/macos/Sources/FireSkyNative/LocalServerController.swift) 新增 `stopAndWait()` 同步等待子进程释放端口，并在 `start()` 绑定前自动回收同工作区同端口残留的旧 `firesky-engine http` 孤儿进程；[Updater.swift](apps/macos/Sources/FireSkyNative/Updater.swift) 与 [FireSkyApp.swift](apps/macos/Sources/FireSkyNative/FireSkyApp.swift) 改为在安装新包后先 `beginUpdaterRelaunch()` 停服停机、再通过短接力拉起新版 `.app`。
  Added synchronous `stopAndWait()` and `terminateStaleHTTPServers(workspace:port:)` pre-bind reclamation in [LocalServerController.swift](apps/macos/Sources/FireSkyNative/LocalServerController.swift), and updated [Updater.swift](apps/macos/Sources/FireSkyNative/Updater.swift) + [FireSkyApp.swift](apps/macos/Sources/FireSkyNative/FireSkyApp.swift) (`beginUpdaterRelaunch()`) to stop port 8765 cleanly before relaying into the newly installed `.app`.
- **macOS 雷达 Top-3 方位标签不换行与 UI 夹具扩展**：[WorkbenchResultsViews.swift](apps/macos/Sources/FireSkyNative/WorkbenchResultsViews.swift) 加宽 4 字方位标签并收紧评分条比例，[WorkbenchSnapshot.swift](apps/macos/Tests/WorkbenchSnapshot.swift) 补齐 `spectral_color` / `azimuth_radar` 与滚动截屏验证。
  Polished Top-3 direction labels (`width: 54`, single-line) and capped score bars in [WorkbenchResultsViews.swift](apps/macos/Sources/FireSkyNative/WorkbenchResultsViews.swift), and verified workbench/settings rendering via [WorkbenchSnapshot.swift](apps/macos/Tests/WorkbenchSnapshot.swift).

## v2.0.2 (2026-11-26)

macOS 光谱预测云色与 16 方位观测雷达双栏视觉重构、雷达比例尺 (`0..1`) 修复、`glow_spectrum.rs` 时间对齐修复与 AltStore v2 元数据补齐。
macOS dual-column redesign for Spectral Glow Palette & 16-Direction Azimuth Radar, `0..1` radar scale fix, `glow_spectrum.rs` `valid_time_local` alignment fix, and AltStore Source v2 metadata fix.

- **光谱时刻与 `0..1` 雷达比例尺修复**：[glow_spectrum.rs](engine/src/glow_spectrum.rs) 改用 `valid_time_local` 匹配 `best_time_local` 并自动推算 `offset_minutes`，消除多步进全显示 `0m` 及峰值错位问题；[WorkbenchResultsViews.swift](apps/macos/Sources/FireSkyNative/WorkbenchResultsViews.swift) 将雷达比例尺与徽标从误用的 `/ 2.5` 修正为后端真实的 `0.0–1.0`（百分比显示）。
  Fixed [glow_spectrum.rs](engine/src/glow_spectrum.rs) to match `best_time_local` via `valid_time_local` and derive `offset_minutes`, and fixed the macOS [WorkbenchResultsViews.swift](apps/macos/Sources/FireSkyNative/WorkbenchResultsViews.swift) azimuth radar radius scaling and score readout from `/ 2.5` to the true `0.0–1.0` backend range.
- **macOS 光谱云色与 16 方位雷达双栏排版重构**：[WorkbenchResultsViews.swift](apps/macos/Sources/FireSkyNative/WorkbenchResultsViews.swift) 在宽屏下并排展示两张卡片并加入行内 `GFS | EC` 切换；光谱卡改为竖向天顶→地平线渐变预览与等宽连续色彩时间带（`HH:mm` 起/峰/止刻度，不再硬截断滚动胶囊），雷达卡新增 8 方位刻度、虚线太阳射线、高对比太阳标记与 Top-3 方位云幕/低云遮挡明细条。
  Redesigned `SpectralColorBannerView` (vertical Zenith-to-Horizon sky swatch + full-width continuous color timeline with `HH:mm` ticks) and `AzimuthRadarView` (8-spoke compass, dashed solar ray, high-contrast sun marker, and Top-3 bearing breakdown) in a responsive dual-column layout with inline `GFS | EC` switching.
- **AltStore Source v2 源兼容修复**：[update_altstore_source.py](scripts/update_altstore_source.py) 与 [altstore-source.json](altstore-source.json) 补齐 `apps[0].localizedDescription`、`subtitle` 与 `appPermissions` 等 AltStore v2 必需字段。
  Added required `apps[0].localizedDescription`, `subtitle`, `appPermissions`, and source metadata fields in [update_altstore_source.py](scripts/update_altstore_source.py) and [altstore-source.json](altstore-source.json).

## v2.0.1 (2026-11-26)

CAMS ADS 同指纹队列保留期延长至 24 小时（孤儿仍 4 小时清理），以及 macOS 应用升级后后台同步助手自动热更新重载。
CAMS ADS 24-hour matching-fingerprint queue retention (keeping 4-hour orphan cleanup) and automatic macOS background sync helper reload after app upgrades.

- **CAMS ADS 双策略队列保留**：[ads.rs](engine/src/ads.rs) 将 `Config::default().job_max_age_seconds` 恢复为 24 小时（`86400s`），新增 `orphan_job_max_age_seconds`（4 小时 / `14400s`）并在 `cleanup_stale_ledger` 按请求指纹区分：与当前周期指纹一致的排队任务保留 24 小时继续接回，避免 ADS 高峰排队超 4 小时被删除重排；已被新周期取代的不同指纹孤儿仍在 4 小时后 `DELETE` 清理。
  Separated ADS job ledger retention in [ads.rs](engine/src/ads.rs) into 24h (`job_max_age_seconds = 86400s`) for matching active fingerprints and 4h (`orphan_job_max_age_seconds = 14400s`) for superseded different-fingerprint orphans, preserving queue position across busy ADS windows without leaving stale concurrent slots behind.
- **macOS 升级后自动重载后台同步助手**：[SyncHelperInstaller.swift](apps/macos/Sources/FireSkyNative/SyncHelperInstaller.swift) 与 [Store.swift](apps/macos/Sources/FireSkyNative/Store.swift) 在 `launchd` plist 写入 `FIRESKY_HELPER_VERSION`，应用覆盖更新或路径变化后启动时自动按原间隔重载后台助手并切换至新版引擎进程。
  Added `FIRESKY_HELPER_VERSION` tracking and automatic launchd reload on startup in [SyncHelperInstaller.swift](apps/macos/Sources/FireSkyNative/SyncHelperInstaller.swift) and [Store.swift](apps/macos/Sources/FireSkyNative/Store.swift) so upgraded `.app` installs immediately transition the background sync helper to the new engine binary.
- **修复后台同步通知点击打开“脚本编辑器”**：移除 [FireSkySyncHelper](apps/macos/Sources/FireSkySyncHelper/main.swift) 的 `osascript display notification` 调用，改为经 `DistributedNotificationCenter` 由主应用 [FireSkyApp.swift](apps/macos/Sources/FireSkyNative/FireSkyApp.swift) 与 [ReminderCenter.swift](apps/macos/Sources/FireSkyNative/ReminderCenter.swift) 以原生 `UNUserNotificationCenter` 投递横幅通知，点击直接唤起 FireSky 设置页。
  Removed `osascript display notification` from [FireSkySyncHelper](apps/macos/Sources/FireSkySyncHelper/main.swift) (which macOS attributed to Script Editor) and routed sync-completion notifications via `DistributedNotificationCenter` to native `UNUserNotificationCenter` banners in [FireSkyApp.swift](apps/macos/Sources/FireSkyNative/FireSkyApp.swift) and [ReminderCenter.swift](apps/macos/Sources/FireSkyNative/ReminderCenter.swift) so clicking opens FireSky directly.

## v2.0.0 (2026-11-26)

物理光谱火烧云色彩预测、16 方位观测雷达、高分预警通知、移动端扫码配对、追霞海报卡与 AltStore 自动订阅源。
CIE 1931 physical spectral glow color prediction, 16-direction azimuth glow radar, high-score glow alerts, mobile QR code pairing, PNG glow poster cards, sync UX clarity, and an auto-updating AltStore source.

- **CIE 1931 物理光谱云色预报**：[glow_spectrum.rs](engine/src/glow_spectrum.rs) 结合 5778K 黑体光谱与 Rayleigh / Mie 云底散射计算单点峰值色相、天空四色渐变与时间轴颜色条，macOS、iOS、Android、Windows 与 Web 全端原生渲染。
  Added CIE 1931 spectral glow calculation in [glow_spectrum.rs](engine/src/glow_spectrum.rs) (5778K Planck + Rayleigh/Mie cloud-base scattering emitting peak hex, sky gradient, and timeline steps) rendered across macOS, iOS, Android, Windows, and Shared Web.
- **16 方位火烧云观测雷达**：[cross_section.rs](engine/src/cross_section.rs) 基于 100–300 km 云幕与近场低云遮挡输出 16 方位 `azimuth_radar` 极坐标载荷（含最佳拍摄方位与太阳方位提示），全端可视化展示推荐拍摄朝向。
  Added 16-direction `azimuth_radar` payload in [cross_section.rs](engine/src/cross_section.rs) balancing 100–300 km cloud canvas against near-field low-cloud blockage, with native radar canvases across macOS, iOS, Android, Windows, and SVG radar in Shared Web.
- **高分火烧云推送预警**：[alert_rules.rs](engine/src/alert_rules.rs) 在 GFS / EC 后台同步完成后仅读取本地缓存评估关注点位（含 7 天去重账本），支持 Bark、Server酱 与通用 JSON Webhook，macOS 端配套设置面板、测发校验与 `UNUserNotificationCenter` 系统横幅提醒。
  Added cache-only post-sync evaluator in [alert_rules.rs](engine/src/alert_rules.rs) supporting Bark, ServerChan, and JSON webhooks with 7-day deduplication, plus macOS alert settings UI and immediate `UNUserNotificationCenter` notification banners.
- **移动端扫码配对与追霞海报卡**：macOS 服务端控制块新增公网隧道 URL（Cloudflare Tunnel 等）设置与 CoreImage 二维码生成（`firesky://connect?url=...&token=...`），iOS (`QRScannerSheet.swift`) 与 Android (`zxing-android-embedded`) 支持相机扫码与剪贴板粘贴一键配对；macOS 结果页支持一键复制/保存 PNG 追霞海报卡、模型分歧提示、`±4h` 临近实况直达、参数变更 `●` 提醒及收藏点位备注。
  Added `firesky://connect?url=...&token=...` QR code generation on macOS and camera QR scanning + clipboard URI pairing on iOS and Android, plus macOS PNG glow poster export/copy, GFS/EC divergence callout, 1-tap `±4h` Satellite Nowcast jump, dirty-parameter `●` indicator, and favorite spot notes.
- **同步进度与后台状态消歧**：[desktop_sync.rs](engine/src/desktop_sync.rs) 新增按数据源独立百分比 `source_percent`；`bytes == 0` 缓存校验阶段显示“校验缓存”而非 `0.0 MB/s` 下载假象；后台助手（`FireSkySyncHelper`）持有锁期间各端显示动态“后台同步中”并屏蔽上一轮陈旧错误。
  Added per-source `source_percent` and `"校验缓存"` cache-check status when `bytes == 0` in [desktop_sync.rs](engine/src/desktop_sync.rs), and updated desktop/mobile settings to show live background sync status while suppressing stale errors from previous rounds.
- **AltStore 自动订阅源**：新增 [altstore-source.json](altstore-source.json) 与 [update_altstore_source.py](scripts/update_altstore_source.py)，CI 每次发布 iOS IPA 时自动更新并上传 `altstore-source.json`。
  Added [altstore-source.json](altstore-source.json) and [update_altstore_source.py](scripts/update_altstore_source.py) wired into CI release workflows so AltStore/SideStore users receive automatic IPA updates.

## v1.10.5 (2026-11-26)

macOS 最小化/关窗重开修复、后台助手工作区校验修复、CAMS ADS 孤儿任务 4 小时自动清理与 CI Node 24 升级。
macOS minimize/close reopen fix, background helper workspace verification fix, 4-hour CAMS ADS orphan cleanup, and GitHub Actions Node 24 upgrade.

- **macOS 最小化/关闭后正常重开主窗口**：[FireSkyApp.swift](apps/macos/Sources/FireSkyNative/FireSkyApp.swift) 严格过滤 `canBecomeMain && !isSheet && styleMask.contains(.titled)`，排除 `NSStatusItem` 内部创建的 `NSStatusBarWindow`，并在点击 Dock 图标时无条件还原最小化窗口或重新呼出主窗口；[Store.swift](apps/macos/Sources/FireSkyNative/Store.swift) 与 [Workbench.swift](apps/macos/Sources/FireSkyNative/Workbench.swift) 为重开窗口增加 `connect()` 在线幂等保护与启动更新检查去重，关窗再开秒出且不闪断本地服务。
  Fixed macOS window restoration after minimize or close in [FireSkyApp.swift](apps/macos/Sources/FireSkyNative/FireSkyApp.swift) by strictly filtering out `NSStatusBarWindow` (`canBecomeMain && !isSheet && styleMask.contains(.titled)`) and handling Dock reopen unconditionally; added `connect()` online idempotency and auto-update check deduplication in [Store.swift](apps/macos/Sources/FireSkyNative/Store.swift) & [Workbench.swift](apps/macos/Sources/FireSkyNative/Workbench.swift).
- **macOS 后台助手工作区校验修复**：[SyncHelperInstaller.swift](apps/macos/Sources/FireSkyNative/SyncHelperInstaller.swift) 新增 `workspaceFromPlist(_:)`，优先从 `EnvironmentVariables["FIRESKY_WORKSPACE"]` 读取已安装助手的数据目录（同时兼容旧版 `--workspace` 参数），使更改数据目录后的不一致提示真正生效。
  Fixed [SyncHelperInstaller.swift](apps/macos/Sources/FireSkyNative/SyncHelperInstaller.swift) `installedWorkspace(expected:)` to inspect `EnvironmentVariables["FIRESKY_WORKSPACE"]` (with legacy `--workspace` fallback) so workspace mismatch detection works accurately.
- **CAMS ADS 陈旧孤儿任务 4 小时清理**：[engine/src/ads.rs](engine/src/ads.rs) 将 `Config::default().job_max_age_seconds` 从 24 小时缩紧至 4 小时（`14400s`），及时向 Copernicus ADS 发送 best-effort `DELETE` 清理被新周期取代或超时的旧排队任务，释放账号并发配额。
  Reduced default `job_max_age_seconds` in [engine/src/ads.rs](engine/src/ads.rs) from 24h to 4h (`14400s`) so superseded/abandoned ADS queue entries are cleaned up via best-effort `DELETE` sooner.
- **CI 动作升级至 Node 24**：将 [ci.yml](.github/workflows/ci.yml) 与 [native-desktop.yml](.github/workflows/native-desktop.yml) 的官方 actions（`checkout@v7`、`setup-node@v7`、`setup-java@v6`、`setup-python@v7`、`setup-dotnet@v6`、`upload-artifact@v7`、`download-artifact@v8`）升级为原生 Node 24 版本，消除 Runner 弃用警告。
  Upgraded official GitHub Actions across [ci.yml](.github/workflows/ci.yml) and [native-desktop.yml](.github/workflows/native-desktop.yml) to Node 24 major releases.

## v1.10.4 (2026-11-25)

macOS 菜单栏常驻与后台助手协同、CAMS ADS 排队轮询抗抖动、iOS 侧载 IPA 图标与 Ad-Hoc 签名修复，以及按路径精准触发的 CI / 独立移动端发版流水线。
macOS menu-bar background persistence with launchd helper handoff, resilient CAMS ADS queue polling, iOS sideload IPA icon & Ad-Hoc signature fix, and path-gated CI / independent mobile releases.

- **macOS 关窗驻留后台与同步调度协同**：[FireSkyApp.swift](apps/macos/Sources/FireSkyNative/FireSkyApp.swift) 将主窗口改为关闭后驻留顶部菜单栏图标（`NSStatusItem`，实时显示后台同步/本地服务/助手状态，支持一键呼出主窗口、立即同步与退出），点击 Dock 图标也可重开窗口，`Cmd+Q` 或菜单点击退出才终止应用与本地 HTTP 服务；[Store.swift](apps/macos/Sources/FireSkyNative/Store.swift) 在已安装并加载 `launchd` 后台同步助手时让出定时 `syncTick` 给独立 `FireSkySyncHelper` 进程，避免主应用抢跑排队轮询并导致退出被拦截。
  Updated macOS [FireSkyApp.swift](apps/macos/Sources/FireSkyNative/FireSkyApp.swift) so closing the main window keeps FireSky running in the menu bar (`NSStatusItem` with status indicator, reopen/sync/quit actions, and Dock reopen), while [Store.swift](apps/macos/Sources/FireSkyNative/Store.swift) yields scheduled `syncTick` rounds to the installed `launchd` `FireSkySyncHelper` daemon so quitting the GUI app isn't blocked by background queue waits.
- **CAMS ADS 队列轮询抗抖动**：[engine/src/ads.rs](engine/src/ads.rs) 将队列状态轮询默认间隔放宽至 `2s → 20s` 降低服务端限流压力，并将瞬时 `5xx`、`429`、`408` 与网络波动归类为可恢复状态（按 `20s → 30s → 45s → 60s` 退避并发送心跳事件继续等待 2 小时总配额），接回账本遇瞬时 `500` 时保持指纹接回而不重复 `POST` 提交；[engine/src/cams_data.rs](engine/src/cams_data.rs) 补充对应中文重试进度提示。
  Hardened ADS job polling in [engine/src/ads.rs](engine/src/ads.rs) (`2s → 20s` cadence, exponential backoff `20s → 60s` on transient `5xx`/`429`/network blips without breaking the 2-hour queue wait or re-submitting ledger jobs) and added retry progress messaging in [engine/src/cams_data.rs](engine/src/cams_data.rs).
- **iOS 侧载 IPA 图标与 Ad-Hoc 签名槽位**：新增不透明 1024×1024 [AppIcon](apps/mobile-ios/FireSkyMobile/Assets.xcassets) 并更新 [native-desktop.yml](.github/workflows/native-desktop.yml) 在打包 `.ipa` 前执行 `codesign --force --deep --sign -` 写入标准 `LC_CODE_SIGNATURE` 槽位与 `_CodeSignature/CodeResources`，修复 AltStore / SideStore / Sideloadly 安装失败。
  Added an opaque 1024×1024 iOS [AppIcon](apps/mobile-ios/FireSkyMobile/Assets.xcassets) catalog and an Ad-Hoc `codesign --force --deep --sign -` slot in [native-desktop.yml](.github/workflows/native-desktop.yml) so AltStore / SideStore / Sideloadly can re-sign `FireSky-ios-arm64.ipa` cleanly.
- **CI 路径过滤与独立移动端发布**：[ci.yml](.github/workflows/ci.yml) 通过 `dorny/paths-filter` 按改动目录精确触发对应平台验证并消除重复构建；[native-desktop.yml](.github/workflows/native-desktop.yml) 仅在 `v*` / `mobile-v*`（带 `--latest=false` 不顶掉桌面端更新器）或手动 `workflow_dispatch`（支持选端与 `--clobber` 补丁已有 Release）时执行发版打包。
  Refactored [ci.yml](.github/workflows/ci.yml) to path-gate daily jobs and eliminate duplicate runs, and updated [native-desktop.yml](.github/workflows/native-desktop.yml) for `v*` full releases, `--latest=false` `mobile-v*` releases, and selective `workflow_dispatch` patching.

## v1.10.3 (2026-11-25)

移动端只读瘦客户端加固、Android 嵌入式交互地图与 UI 升级，以及 CAMS ADS 排队任务持久化接回。
Read-only mobile thin-client hardening, Android embedded interactive Leaflet maps & UI polish, plus CAMS ADS job ledger persistence and reattach.

- **移动端严格只读瘦客户端（仅看预测不改远端）**：Rust HTTP 服务（[engine/src/http/desktop.rs](engine/src/http/desktop.rs)）将 `save_retention_settings` / `apply_retention_settings` / `save_data_sync_settings` / `data_sync_run` / `data_delete_preview` / `data_delete_execute` / `terrain_download` / `task_forget` 从远端白名单移除并返回 `404`；iOS 与 Android 同步收口数据管理、任务历史与设置「服务端」页为只读视图（保留只读状态展示与桌面端引导）。
  Hardened remote HTTP thin-client boundaries by blocking server-mutation RPCs (`404 Not Found`) in Rust and converting iOS & Android Data, History, and Settings Server tabs into strictly read-only status views.
- **Android 嵌入式交互地图与启动稳定性修复**：引入本地 Leaflet 1.9.4 + `https://appassets.androidplatform.net` 安全映射，在单点观测卡（228dp 地图优先卡片、浅色高德 `style=7` 街道图 / 深色反色夜间底图）、全屏点选弹层（`MapPickerDialog`）及区域范围/热力视图中支持交互选点与缩略图联动；优化未连接横幅与原生网络错误提示；修复连接桌面端存在大型区域预测快照时冷启动自动恢复触发 131 MB OOM 闪退（新增 48 MB 有界读取、`largeHeap` 与冷启动仅自动恢复单点/实况结果）。
  Added interactive embedded Leaflet 1.9.4 maps on Android (228dp map-first LocationCard, fullscreen `MapPickerDialog`, regional `style=7` basemap & bounds/heatmap, light + inverted dark themes), sleeker offline/error banners, and startup OOM protection (48 MiB bounded HTTP reader, `largeHeap`, and skipping multi-dozen-MB regional auto-restore on cold boot).
- **CAMS ADS 任务账本持久化与断线接回**：在 [engine/src/ads.rs](engine/src/ads.rs) 新增工作区 `state/ads-jobs.json` 任务账本（跨进程锁与原子写、不含密钥），按规范化请求指纹在取消、超时或重启后自动接回已排队/已完成的 ADS 任务而不再重复 `POST` 挤占并发配额，并在启动时尽力 `DELETE` 超过 24 小时的孤儿任务。
  Added workspace `state/ads-jobs.json` ADS job ledger persistence with cross-process locking so cancelled/interrupted runs reattach to queued or completed ADS jobs instead of submitting duplicate requests, plus best-effort `DELETE` cleanup for stale (>24h) orphans.

## v1.10.2 (2026-11-25)

桌面端应用内更新下载提速与默认系统代理修复，以及后台数据同步按数据源独立加锁与指数退避自动恢复。
Faster in-app desktop updater downloads with automatic default system-proxy routing, plus per-source background data sync locking and exponential-backoff auto-recovery.

- **后台数据同步防永久停摆 + 按数据源独立锁**：连续失败 3 次后改用指数退避冷却（30m → 60m → 120m → 240m 封顶）并到期半开自动恢复；改为快源优先（`gfs -> ec -> cams`）与按源独立跨进程文件锁（`sync-gfs.lock` / `sync-ec.lock` / `sync-cams.lock`），CAMS ADS 排队 10–60 分钟不再阻塞 GFS/EC，且定时器检测到进行中时静默跳过并在全端设置页展示「后台同步中」状态。
  Replaced permanent suspension after 3 consecutive failures with exponential-backoff cooldown (30m → 60m → 120m → 240m cap) and half-open automatic retry; switched to fast-first source ordering (`gfs -> ec -> cams`) with per-source cross-process file locks (`sync-gfs.lock`, `sync-ec.lock`, `sync-cams.lock`) so long CAMS ADS queues never block GFS/EC, while due-checks report `"sync_in_progress"` quietly and clients show a "Syncing in background" badge.
- **桌面端应用内更新提速与默认系统代理修复**：macOS `Updater` 将 `@MainActor` 逐字节 `session.bytes(for:)` 替换为后台 `URLSessionDownloadTask` + `URLSessionDownloadDelegate` 大块直写，并将 SHA256 校验移出主线程，下载速度追平浏览器；补全环境变量 HTTPS 代理键并在无环境变量时默认走系统代理；Windows `Updater` 修复无环境变量时显式 `Proxy = null` 意外关闭系统代理的问题，并修复下载循环未触发进度刷新的问题；双端补充实时下载速度显示与「浏览器下载」快捷入口。
  Replaced the macOS `@MainActor` byte-by-byte `session.bytes(for:)` loop with a background `URLSessionDownloadTask` + `URLSessionDownloadDelegate` and off-main-thread SHA256 verification to match browser download speeds; completed HTTPS proxy dictionary keys when env proxies are set while preserving default macOS system proxy when unset; fixed Windows `HttpClientHandler.Proxy = null` disabling system proxies and missing `Notify()` in the zip download loop; added live download speed readouts and a "Download in Browser" action on both desktop apps.

## v1.10.1 (2026-11-25)

iOS / Android 全面转型纯原生瘦客户端（直连 Mac / Windows / Docker 服务端，移除笨重本地内嵌引擎与 131 MB ecCodes）、新增 iOS `.ipa` 随 Release 自动发布、移动端补齐区域预测（中国热力图 + 城市排行）与卫星实况、实时 SSE 进度流、卫星实况负仰角晴空隙物理判据升级，以及桌面包体瘦身与模块化重构。
Rebuilt iOS & Android as pure native thin clients (connecting to Mac/Windows/Docker servers over real-time SSE, dropping embedded local engine & 131 MB ecCodes), added automated iOS `.ipa` Release builds, shipped mobile Regional Forecast (China heatmap + city ranking) and Satellite Nowcast, upgraded negative-elevation nowcast horizon-gap physics, pruned desktop ecCodes bundles (~130 MB → ~42 MB), eliminated Rust/WinUI compiler warnings, and modularized oversized client/engine files.

**移动端纯瘦客户端 + 区域预测 + 卫星实况 + 实时 SSE / Mobile Thin Clients, Regional & Nowcast, Real-Time SSE**

- **iOS & Android 瘦客户端转型（告别手机本地卡顿与大包体）**：彻底剥离手机端内嵌 `engine-mobile`、JNI / FFI 与 131 MB `ecCodes` 资源；首次打开展示 macOS 风格「连接 FireSky 服务器」引导卡（支持 Cloudflare Tunnel HTTPS 与局域网 HTTP + Bearer Token），Android 通用 APK 瘦身至 ~16 MB（debug）、iOS Release `.app` 仅 ~7.2 MB，CI 同步新增未签名可侧载 **`FireSky-1.10.1-ios-arm64.ipa`** 自动打包随 Release 发布。
  Converted iOS & Android to pure native remote thin clients by stripping `engine-mobile`, JNI/FFI, and 131 MB `ecCodes` assets; added a first-run server-connection onboarding card (Cloudflare Tunnel HTTPS & LAN HTTP + Bearer token), slashed APK/app sizes, and added automated unsigned sideloadable `FireSky-1.10.1-ios-arm64.ipa` builds to GitHub Releases.
- **移动端补齐「区域预测」与「卫星实况」**：iOS 与 Android 工作台顶部新增 macOS 同款三模式胶囊切换（单点预测 / 区域预测 / 卫星实况），支持中国及预设区域墨卡托热力图、色标图例、点按检视与一键转单点、可检索城市排行、卫星实况 4 小时窗口指引、5 分钟质量曲线、拉格朗日云顶亮温趋势与地平线晴空隙/阴云遮挡诊断，并支持从任务历史直接恢复区域与实况结果。
  Added a 3-mode capsule switcher (Point / Regional / Nowcast) on iOS & Android with China/regional Mercator heatmaps, color legends, tap-to-inspect + open-in-point, searchable city rankings, 4-hour nowcast guidance, 5-minute quality curves, Lagrangian trend + horizon-gap/overcast diagnostics, and full history restoration.
- **远程模式实时 SSE 流式推送**：Rust 服务端 `engine/src/http/desktop.rs` 新增 `GET /api/v1/firesky/desktop/jobs/{request_id}/events`（基于 `broadcast` 即时推送进度与终态，兼容已完结任务立即回报）；iOS 与 Android `RemoteHttpTransport` 优先消费实时 SSE 流并在旧服务端 404 或断流时无感降级回自适应轮询。
  Added `GET /api/v1/firesky/desktop/jobs/{request_id}/events` SSE streaming to the Rust HTTP server and upgraded iOS/Android `RemoteHttpTransport` to stream progress & terminal events in real time with transparent fallback to adaptive polling.

**卫星实况算法升级与工程瘦身 / Nowcast Physics & P2 Engineering Cleanup**

- **卫星实况负仰角晴空隙 vs 连续厚阴云判据**：`desktop_nowcast_assessment.rs` 与 `nowcast_runtime.rs` 在太阳负仰角下评估远端太阳方向云下遮挡光学厚度，计算 `horizon_gap_score` 与 `overcast_shadow_factor`——厚阴云封死地平线时抑制 `dawn_boost` 虚高，远端存在晴空隙且云底高于受光高度时保留完整底面受光亮度。
  Upgraded negative-elevation solar ray-tracing in `desktop_nowcast_assessment.rs` & `nowcast_runtime.rs` with `horizon_gap_score` and `overcast_shadow_factor` to suppress false `dawn_boost` inflation under solid horizon overcast while preserving clear-gap high/mid cloud illumination.
- **桌面安装包 `ecCodes` 裁剪（~130 MB → ~42 MB）**：macOS 与 Windows 打包脚本（`bundle-macos-eccodes.mjs` / `bundle-vcpkg-eccodes.mjs` / `scripts/prune_eccodes_definitions.sh`）移除未使用的 `bufr`/`grib1`/`grib3`/`taf`/`metar` 等 12 个非 GRIB2 目录，节省 ~88 MiB 并通过真 GRIB2 解码回归校验。
  Pruned 12 unused non-GRIB2 directories (`bufr`, `grib1`, `grib3`, `taf`, `metar`, etc.) from macOS & Windows `ecCodes` bundles (~130 MB → ~42 MB, saving ~88 MiB) verified against real GRIB2 decode tests.
- **编译警告清零、模块化拆分与 Compose UI 测试**：清零 `engine/` 全量 Rust 编译警告与 Windows WinUI 5 条 C# 警告；拆分 macOS `Workbench.swift`（4,715→1,062 行）、`DialogViews.swift`（2,018→880 行）、`engine/src/desktop_runtime.rs`、iOS `Store.swift` 与 Android `WorkbenchStore.kt`；新增 Android Jetpack Compose UI 测试套件（`WorkbenchComposeUiTest.kt`）。
  Eliminated all Rust & WinUI compiler warnings, modularized macOS `Workbench.swift`/`DialogViews.swift`, `desktop_runtime.rs`, iOS `Store.swift`, and Android `WorkbenchStore.kt`, and added Android Jetpack Compose UI tests.

## v1.10.0 (2026-11-24)

全端视觉设计统一对齐 macOS Liquid Glass 基准（Windows / iOS / Android）与手机端远程服务器模式（直连 Mac 局域网 / Cloudflare Tunnel）。
Cross-platform UI parity with the macOS Liquid Glass baseline (Windows, iOS, and Android) plus Mobile Remote Server Mode (direct connection to Mac over LAN or Cloudflare Tunnel).

**手机端远程服务器模式 / Mobile Remote Server Mode (iOS & Android + Rust HTTP)**

- **直连 Mac 缓存与算力（CF Tunnel / 局域网）**：iOS 与 Android 新增 `RemoteHttpTransport`（实现 `EngineTransport` 协议，支持 `Authorization: Bearer <token>`、`GET /desktop/status` → `POST /desktop/jobs` → 自适应轮询进度 → `release`/`cancel`，以及 Mac 重启后 `409 engine_exited` 自动重连），可在 `设置 → 高级 → 远程服务器（Mac / CF Tunnel）` 配置服务端地址与令牌、一键测试连接并切换；连接后手机工作台显示「远程 Mac」徽标，直接复用 Mac 的 GFS/EC/CAMS/地形缓存、预测计算与任务历史。
  Added `RemoteHttpTransport` for iOS (Keychain-backed token + `NSAllowsLocalNetworking`) and Android (`HttpURLConnection` + private preferences + `INTERNET`), enabling direct access to a Mac running FireSky's built-in HTTP server over Cloudflare Tunnel HTTPS or LAN HTTP with connection testing, progress streaming, automatic `409 engine_exited` recovery, and a live "Remote Mac" status pill.
- **Rust 服务端安全扩展**：`engine/src/http/desktop.rs` 放行移动端工作台所需的同步/库存/保留清理/地形接口（`apply_retention_settings`、`data_sync_settings`、`save_data_sync_settings`、`data_sync_run`、`data_delete_preview`、`data_delete_execute`、`terrain_inventory`、`terrain_download`），同时继续禁止远程修改 `save_cams_key` 保护本地凭证安全。
  Expanded the HTTP desktop RPC allowlist in `engine/src/http/desktop.rs` for remote sync, retention cleanup, cache deletion, and terrain operations while keeping `save_cams_key` local-only.

**Windows / iOS / Android 视觉与功能全面对齐 macOS**

- **Android**：全面重构为 macOS `FSDesign` 暮色美学——新增对角底色 + 右上暖霞与左下冷光径向氛围背景、`16dp` 浮动软卡片与柔和投影、铜橙-琥珀渐变主按钮、顶部胶囊分类设置栏（含珊瑚底线指示条）、2×2 运行状态摘要卡、图标徽标分组卡、`34sp Bold` 等宽数字（`tnum`）评分排版、全新立体火烧云自适应图标；补齐同步间隔 `5–1440` 分钟、保留清理、云属代理卡片、逐时台账折叠、周期龄确认门控与页面级错误/旧参数隔离。
  Redesigned Android Compose UI to match macOS `FSDesign` (atmospheric radial-glow backdrop, `16dp` soft-shadowed cards, copper-amber CTA, top capsule Settings bar with coral indicator, 2×2 runtime summary card, icon-badge grouped cards, tabular hero typography, new adaptive sunset-cloud icon) and reached full feature parity (5–1440 min sync, retention cleanup, cloud genus proxy, ledger filtering, cycle-age confirmation, per-page error/stale isolation).
- **Windows**：同步 macOS 浅/深色 22 项 `FSDesign` 色板与背景光晕、全站统一 `CornerRadius="14"` 卡片并修复 2 处边框色误作填充的 Bug；左侧观测点/观测参数收入独立浮动卡片；设置页升级为顶部居中胶囊分类栏 + 居中 `820px` 图标徽标卡片组 + 4 格运行状态摘要卡；补齐新火烧云向量 Logo、中国默认区域与平滑渲染、周期龄确认、云属代理、页面级错误隔离、隐藏内部 `native-nowcast-map-publication-not-requested` 提示及 GitHub 403/429 更新回退。
  Aligned WinUI 3 with macOS `FSDesign` light/dark tokens, unified `14px` cards, fixed stroke-as-fill brush bugs, grouped the left rail into floating cards, upgraded Settings to a centered top capsule bar + `820px` icon-badge cards + 4-tile runtime summary, and added the new vector brand mark, China default regional view, cycle-age confirmation, cloud genus proxy, per-page error isolation, and updater 403/429 fallback.
- **iOS**：统一 `14pt` 卡片圆角与柔光圆角搜索栏、历史列表升级为分组卡片、小屏 iPhone 自适应布局优化，并在模拟器完成浅/深色视觉与全量单测/UI 测试验收。
  Unified `14pt` surfaces, soft-filled rounded search input, grouped History list cards, and compact-width hero/grid layouts, verified on iOS Simulator with light/dark captures and full unit + UI tests.

## v1.9.10 (2026-11-24)

macOS Liquid Glass UI 全面升级、新品牌 Logo、局域网与 Cloudflare Tunnel 外网映射、数据检查 30 秒空等根治、卫星实况多帧/多波段算法升级、中国区域预测加速与中间产物自动清理。
Major macOS Liquid Glass UI refresh, new FireSky logo, built-in LAN & Cloudflare Tunnel HTTP server, 30-second preflight watchdog stall fix, multi-frame / multispectral satellite nowcast upgrades, China regional speedup, and immediate intermediate-artifact cleanup.

**Rust 引擎 / Rust Engine**

- **数据检查 30 秒卡顿根治（150×–690× 提速）**：`desktop_runtime.rs` 看门狗由不可中断 `sleep(30s)` 改为 `Condvar::wait_timeout` + `Drop` 守卫，消除每次 `check`/`prepare`/`forecast`/`data_sync_run` 结束时的 30 秒空等与早退线程泄漏；单点/区域/实况本地检查降至 25–200 ms。
  Replaced the uninterruptible `sleep(30s)` watchdog with a `Condvar` + `Drop` guard in `desktop_runtime.rs`, eliminating the ~30 s tail stall on every `check`/`prepare`/`forecast`/`data_sync_run` RPC (local checks now complete in 25–200 ms).
- **中国区域预测加速与中间产物即时删除**：`assessment.rs` 引入线程安全 `EcCodes` 封装与 `rayon` 并行解码/推导；`desktop_runtime.rs` 让区域主网格与 `city_ranking` 共享本次 `TempDir` 临时衍生缓存，消除重复整轮 GRIB2 解码并在结束时自动销毁；`national.rs` 突破 `MAX_BEARINGS = 16` 截断为频次优先 + 内存受控缓存；单点预测与卫星实况临时 `.rust-bundles`/`.rust-advection` 均改为计算结束即删，保留策略同时清扫旧版遗留 `derived/` 目录。
  Added parallel GRIB/CAMS decoding (`assessment.rs`), shared ephemeral `TempDir` derived cache between regional grid and `city_ranking` (`desktop_runtime.rs`), frequency-ranked bounded multi-bearing solar-path cache (`national.rs`), and immediate deletion of temporary intermediate artifacts (`derived/`, `.rust-bundles/`, `.rust-advection/`).
- **卫星实况多帧光流、多波段剖面与稳定性修复**：采样窗口由 30 分钟 / 2 帧扩至 90 分钟 / 最多 6 帧（`desktop_hsd.rs` / `hsd_provider.rs` 上限扩至 `1..=8`）；块光流引入 2D Hanning 窗、近 3 对帧聚合与 3×3 空间平滑，计算拉格朗日云顶亮温变化率 `lagrangian_b13_trend_k_per_hour` 替换硬编码 `trend_score: 0.5`，并融合 B13–B15 薄卷云与 B07–B13 低云特征修正实况垂直剖面；修复日落前 30 分钟–4 小时平流帧未入评分窗口导致的 `outside the supported five-minute nowcast window` 报错，以及 GFS 过饱和相对湿度（>100%）触发的 `HSD retrieval prior level is invalid` 报错。
  Expanded nowcast window to 90 min / up to 6 scans with windowed multi-pair smoothed block motion, Lagrangian `dB13/dt` `trend_score`, and B13–B15 / B07–B13 vertical profile refinement; fixed both the 30 min–4 h advected scoring-window crash and GFS supersaturated RH (>100%) validation failures.
- **保留策略、同步与质量档位修复**：修复 `cache_retention.rs` 真实 `flock` 检测与 EC/CAMS 周期文件名解析（解决 EC 338 项清理失败不删旧周期）；修复 `sync_cams` 刷新周期与 `desktop_publications` 缓存 `verified=false` 污染问题，支持手动同步 `force: true` 强制核验；同步助手最小监控间隔下调至 **5 分钟**（`5–1440` 分钟轻量探测更新，仅检测到新周期才下载）；`empirical.rs` 将「无明显火烧云」阈值上调至 `0.02`（`0.00`/`0.01` 不再误标「微微烧」）。
  Fixed `cache_retention.rs` real `flock` checks and EC/CAMS cycle parsing, prevented unverified publication probe caching, added `force: true` manual sync, lowered background sync polling minimum to 5 min (`5–1440` min), and raised the "no glow" cutoff to `0.02`.

**macOS 原生桌面 / macOS Native Client**

- **全新火烧云矢量 Logo 与 Liquid Glass 格局升级**：按深蓝紫红底 + 立体火烧云重绘 `BrandMark.swift` 与全套 Retina `FireSky.icns`；隐藏冗余标题栏、56pt 顶栏集成快速外观/重连/更新入口；设置页改为顶部胶囊分类（通用/数据/高级）与独立 `UpdateSheetView` 弹层；更新器补充 `User-Agent` 及 GitHub API 403/429 自动回退 `releases/latest` 重定向解析。
  Shipped the new sculpted sunset-cloud vector logo & Retina `FireSky.icns`, hidden-titlebar Liquid Glass chrome, top-capsule Settings, dedicated `UpdateSheetView`, and GitHub 403/429 release-check fallback.
- **局域网与 Cloudflare Tunnel 内置服务**：新增 `LocalServerController.swift` 并打包内嵌 Web 前端资源（`Contents/Resources/web`），支持 `127.0.0.1`（CF Tunnel 推荐，开启鉴权时自动放行 Tunnel 公网域名 `Host`）与 `0.0.0.0`（局域网）、开机自启、Bearer/Basic 访问令牌（浏览器登录用户名 `firesky` + 令牌）与一键复制 `cloudflared` 命令。
  Added built-in `LocalServerController` with bundled Web UI assets, `127.0.0.1` (Cloudflare Tunnel with remote-host support when token auth is on) and `0.0.0.0` LAN modes, auto-start, token management (`firesky` + token), and one-click `cloudflared` command copy.
- **工作台体验全面打磨**：概览页展示模型云属代理（`cloud_genus_proxy`）；重绘大气剖面图（天空渐变、受光走廊、圆角云层与山地轮廓）；逐时台账默认隐藏未判断/缺测行并可一键展开；区域预测默认中国、支持设默认与平滑热力过渡渲染；数据周期确认改为自定义详情卡片；数据管理页展示结果与附加缓存并说明中间产物自动删除；实现页面级错误隔离、跨页旧参数横幅/空态隔离并屏蔽内部 `native-nowcast-map-publication-not-requested` 警告。
  Surfaced overview cloud genus proxy, redesigned the atmospheric cross-section canvas, filtered unevaluated hourly ledger rows by default, defaulted regional forecast to China with saved default + smooth Mercator heatmap overlay, upgraded cycle-age confirmation & Data Management views, isolated errors/stale banners per page, and suppressed internal nowcast map-publication status codes.

## Unreleased（Windows 对齐，随下一版本发布）

Windows 成正式发布目标：UI 对齐至 v1.5.0 macOS 基准（v1.2.0 信息架构 +
v1.3.0 手动删除/地形下载 + v1.5.0 应用内更新）+ 发布能力（zip + 安装器 +
CI 直发）。
Windows becomes an official release target: the client aligns with the
v1.5.0 macOS baseline (v1.2.0 information architecture plus the v1.3.0
manual deletion and terrain download and the v1.5.0 in-app update) and
ships release capability (self-contained zip, installer, CI publishing).

**Windows UI 对齐 / Windows UI alignment**

- 信息架构对齐 v1.2.0：任务历史独立页（列表 + 详情双栏、全部/主动任务/
  后台同步筛选、本地时区显示、事件时间线）、设置四分类（通用/数据/
  位置与海拔/高级，切类保留草稿）、数据管理瘦身（探测与同步迁入设置 → 数据）。
  The Windows client matches the v1.2.0 information architecture:
  standalone Task History with list/detail split and filters, four-category
  Settings with per-category drafts, and the slimmed Data Management page.
- v1.3.0 对齐：数据管理页每周期与每数据源删除入口
  （`data_delete_preview`/`data_delete_execute`，确认框展示范围/文件数/预计
  释放，执行后报告已删/跳过/失败并刷新库存）；数据管理页「地形 SRTM」面板
  （`terrain_inventory` 点状态与区域估算确认 → `terrain_download` 区域/全球/
  点级下载，批量进度含总体百分比/已下载/缺失/失败/当前瓦片，可取消续传）。
  v1.3.0 alignment: per-cycle and per-source delete entries on the data page
  with a scoped confirmation dialog and result summary, plus the terrain
  panel with region-preset estimate confirmation, bulk/point downloads and
  aggregate progress.
- v1.5.0 对齐：设置 → 通用「软件更新」（检查更新、发布说明折叠、下载进度
  与取消、启动静默检查默认开可关）；下载完成后执行 SHA256SUMS.txt 校验，
  解压暂存后由批处理自替换应用目录并自动重启；无写权限时给出手动安装
  指引；发现新版本时侧栏设置入口显示绿色徽标。版本比较/资产名匹配/架构
  探测/Release 解析/校验和行解析为纯函数（与 macOS UpdaterChecks 同口径）。
  v1.5.0 alignment: Settings → General "Software update" with check, release
  notes, download progress and an auto-check toggle; after download the
  SHA256SUMS checksum is verified and the zip is staged and swapped in by a
  batch script with automatic relaunch, or an explanatory manual-install
  hint when the install directory is not writable; a green badge appears on
  the sidebar Settings entry. Version comparison, asset matching,
  architecture detection, release parsing and checksum-row parsing are pure
  functions mirroring the macOS UpdaterChecks fixture.
- 点预测深度：GFS/EC 双摘要卡、分组指标卡（双模式并列）、AOD 环境读数
  来源摘要、评分组成面板、对比曲线（缺测断线 + 悬停读数 + 最佳标记）、
  15 列逐时台账、太阳方向剖面图层、点冻结剖面查询、诊断分组。
  Point forecasting gains dual-model hero cards, grouped metric cards,
  AOD provenance, the read-only score-composition panel, comparison curves
  with gaps and hover readouts, the 15-column ledger, solar-path cross
  sections, frozen-profile queries and grouped diagnostics.
- 实况：卫星帧 hero、15 项指标卡、卫星后验概率剖面热图（unknown 琥珀）、
  冻结卫星剖面查询、不可用原因透传。
  Nowcast gains the satellite-frame hero, metric cards, the posterior
  probability profile heatmap with amber unknown cells, frozen satellite
  profile queries and explicit unavailability reasons.
- 区域：hello 预设区域多选 + 自定义范围、地图拖拽绘制（跨 180° 短弧）、
  固定 0–2.5 色带与缺测图例、采样点标注、网格/城市详情与「在单点模式打开」。
  Regional forecasting adds preset regions, drag-drawn bounds with
  antimeridian short-arc semantics, the fixed palette with missing legend,
  sample annotations, cell details and open-in-point.
- 契约与 UX：`metadata`/`payload` 透传 `elevation_source` + `ecmwf_source`、
  周期龄确认（`cycle_age_confirmed`）、任务运行不锁导航、搜索/定位轻量化、
  结果-参数 stale 徽标 + 恢复回填原始参数、错误中文映射与可复制、
  CAMS 凭据 / EC 端点 / 下载连通性探测 / 后台同步（data_sync_* + 60s 心跳）、
  快捷键 Ctrl+1-5 / Ctrl+,、收藏、今天/明天日期、会话持久化、退出确认。
  Contracts and UX: elevation/EC source passthrough, cycle-age confirmation,
  non-blocking navigation during tasks, stale-parameter banner with restore
  backfill, Chinese error mapping, CAMS credentials, EC endpoint and probe
  settings, background sync with a 60-second heartbeat, shortcuts,
  favorites, date tabs, session persistence and exit confirmation.

**Windows 发布能力 / Windows release capability**

- `scripts/build_windows_native.ps1`：单一路径完成引擎/WinUI 构建、载荷校验、
  干净暂存与版本化 zip + SHA256；`FireSkyInstaller.iss` +
  `scripts/build_windows_installer.ps1` 提供 Inno Setup 安装器（卸载保留用户
  数据，WebView2 检测提示）。
  One packaging path builds, verifies, stages and zips the release; an
  Inno Setup installer adds shortcuts and an uninstaller while keeping user
  data.
- CI 恢复 `windows-native`（x64 + ARM64 原生 runner）并在 `v*` tag 时把
  Windows zip / setup 与 macOS DMG 一起直发 GitHub Release（含 SHA256SUMS）。
  CI restores the windows-native matrix and publishes Windows assets on
  version tags alongside the macOS DMGs.
- map.html（Windows 地图文档）：固定色带、缺测灰与图例、区域拖拽绘制、
  采样点标注与网格/采样开关。
  The shared map document gains the fixed palette, missing-data legend,
  drag-drawn bounds and sample annotations.
- 引擎 Windows 修复：首次安装的全新工作区上 inventory/check 报
  「函数不正确。(os error 1)」——`desktop_inventory::resolved()` 逐组件
  canonicalize 会碰到裸 verbatim 盘根（`\\?\C:`）的
  ERROR_INVALID_FUNCTION；修复为仅对真实层级做归一化并容忍 error 1，
  附 Windows 回归测试。应用版本与 `engine/Cargo.toml` 同源注入程序集
  （应用内更新的版本比较依据）。
  Engine fix for Windows: on a fresh workspace the verbatim (`\\?\`) drive
  root made per-component canonicalize fail with ERROR_INVALID_FUNCTION,
  breaking inventory/check before any download; normalized only real path
  levels and tolerated error 1, with a Windows regression test. The app
  assembly now embeds the engine version for in-app update comparison.
> 发布说明：v1.9.5 / v1.9.6 / v1.9.7 因 mobile-release CI 的 Android 交叉
> 工具链问题未产出完整发布物（仓库 .cargo/config.toml 与 linkEngineJni
> 携带 darwin NDK 绝对路径，ubuntu runner 失败；v1.9.7 tag 早于修复提交
> 无法回补）；这些未发布的功能版本随 **v1.9.9** 一并发布——即本版资产包含
> v1.9.5（i18n + 任务详情）、v1.9.6（数据同步专项）、v1.9.7（进度/吞吐/
> 让路/退出守卫）和 v1.9.8（卡死治理与排队透明化）的全部内容。
> Release note: the unreleased v1.9.5–v1.9.8 line ships in **v1.9.9** after CI
> toolchain fixes (portable Android cross paths); this release contains all
> four versions.

## v1.9.9 (2026-11-22)

Windows 插值文案修复与 macOS 冷启动 smoke 诊断加固。
Windows interpolation repair and macOS cold-start smoke diagnostics.

- Windows WinUI：修复动态本地化插值表达式，恢复 x64/ARM64 桌面构建。
- macOS CI：在 `set -e` 下显式捕获启动尝试返回码，确保失败重试和崩溃诊断执行。
  Windows WinUI: repair dynamic localization interpolation expressions and
  restore x64/ARM64 builds. macOS CI: capture startup return codes under
  `set -e` so retries and crash diagnostics run.

## v1.9.8 (2026-11-21)

卡死治理 + 排队透明化 + helper 一致性校验 + Windows 动态文案 i18n。
Stall governance, queue transparency, helper consistency check, and
Windows dynamic-string i18n.

**引擎 / Engine**

- 空闲看门狗：check/prepare/forecast/terrain_download/data_sync 等长任务
  超过 15 分钟没有任何进度事件即自动取消并转明确可重试错误——引擎或
  网络真卡死时 UI 不再永久 busy（退出守卫反复弹窗与界面假死的根因）。
- ADS 队列/读取事件化：排队等待（状态 + 已等待分钟数）与资产分片读取
  （每 32 MiB）持续外发进度，CAMS 排队与慢链路大资产不再是无事件黑箱，
  同时维持看门狗心跳；「慢而活跃」不会被误杀。
  Engine: idle watchdog converts true stalls into retryable failures;
  ADS queue-wait and chunked-read events keep long phases observable.

**桌面 / 客户端**

- macOS 后台助手一致性校验：已安装 plist 烘焙的工作区与当前数据目录
  不一致时在设置页显示警示并引导重装（历史 bug：陈旧路径在别的目录
  全源同步）。
- Windows 动态文案 i18n：553 处界面字符串接入 L10n.T()（状态键与引擎
  参数保持中文原文，仅显示位翻译）；语言切换经视觉树遍历双向幂等。
  macOS helper workspace-mismatch warning; 553 Windows UI strings
  localized while state keys and engine parameters stay untouched.

## v1.9.7 (2026-11-21)

进度与吞吐透明化（prepare 逐文件进度 / ADS 断点续传 / 欠账可视化 / MB/s 吞吐 / EC index 复用 / 手动优先让路）+ 三端 i18n 收尾 + 任务详情打开报告 + web uPlot 试点合并。
Progress & throughput transparency (per-file prepare progress, ADS range
resume, missing-cycle visibility, MB/s throughput, EC index reuse,
manual-priority yield) plus i18n wrap-up on three platforms, report access
from task details, and the web uPlot pilot merge.

**引擎 / Engine**

- prepare 阶段逐文件进度：GFS 8–35% / EC 35–55% / CAMS 55–90% 段内按文件
  细分（替换固定 10% 占位），EC 下载改用与同步轮同款 4 worker 线程池；
  事件带 bytes/elapsed_ms 供吞吐显示。
- ADS 断点续传：资产下载重试不再清空临时文件，从断点 `Range: bytes=N-`
  续传（206 校验 Content-Range 起点；服务端忽略 Range 回 200 时退回全量
  重下），几百 MB 资产失败重试不再从头下载。
- 同步轮/准备阶段进度消息内联实时吞吐（`… · 8.4 MB/s`），事件携带
  bytes/elapsed_ms 机读字段。
- 每源同步状态新增 `missing_cycles` 字段（缺失周期最多 8 个），欠账一眼
  可见。
- 手动优先让路：prepare/forecast 开始时放置跨进程哨兵（1s 重放保持），
  后台同步轮在源边界与文件粒度自动让路（cancelled 不计熔断，崩溃自愈）。
- EC index 跨会话缓存（URL→记录，已发布周期 index 不可变），消除并行
  逐小时下载的 index 重复请求。
  Engine: per-file prepare progress with phase spans, ADS range resume,
  inline MB/s throughput in progress events, missing_cycles field,
  manual-priority yield sentinel for background sync rounds, and a
  cross-session EC index cache.

**桌面 / 移动端**

- macOS 设置/数据页全量 i18n：集中英译表（与 Android values-en 同口径）
  + 94 处显示位 + 22 处格式化模板（t()/tf()），语言来回切换幂等。
- iOS 设置页数据/高级分类接入同源字典（t()/tf()）。
- Windows 界面语言：中心字典 + 视觉树遍历替换（zh↔en 幂等），设置 →
  通用新增语言选择（跟随系统/中文/English，LocalSettings 持久化）。
- macOS 任务详情卡新增「完整报告」入口：直接打开该次预测的已发布
  HTML 报告（html_report_path 契约）。
  macOS settings/data pages fully localized; iOS data/advanced settings
  share the same dictionary; Windows gains interface-language selection
  with a visual-tree applier; macOS task details can open the published
  HTML report.

**macOS 退出守卫修复 / Quit-guard fix**

- 修复退出确认框循环：用户选择「仍要退出」后置位强制标志，后续
  terminate 直接放行；注销/关机等系统反复发起 terminate 时 5s 内不再
  重复弹确认。新增启动兜底：8s 后仍无可见窗口时强制前置主窗口，消除
  「界面没出来」的卡死观感。
  Quit confirmation can no longer loop: explicit exit sets a force flag,
  system-initiated repeated termination is re-confirmed at most once per
  5s, and a launch watchdog brings the main window forward if no window
  is visible 8s after launch.

**Web**

- 合并 feat/web-ui-ux-polish 余下 3 提交：uPlot 试点（WebTrendChart
  两处 SVG 换 canvas 图表）+ Playwright 视觉基线脚手架。视觉基线快照
  为本机测试数据，**不再入库**（用户裁定）：`tests/**/__screenshots__/`
  加入 .gitignore，本地/CI 用 `--update-snapshots=missing` 现场生成。
  Merges the remaining web-ui-ux-polish commits (uPlot canvas pilot,
  visual baseline scaffolding). Snapshot baselines are local test data
  and stay out of the repo (user decision); they are gitignored and
  generated on demand.

## v1.9.6 (2026-11-21)

数据同步专项修复：ADS 大资产自适应超时 + 失败欠账自动补齐 + GFS/EC 并发下载与逐文件进度 + 同步页实时刷新。来源为专项走查（CAM 撞 120s 总超时熔断、失败后 24h+ 不重试、GFS 串行 22 min、杂散 helper 抢带宽）。
Data-sync hardening round: adaptive ADS asset timeouts, automatic retry
after failed rounds, concurrent GFS/EC downloads with per-file progress,
and live sync status refresh.

**引擎 / Engine**

- ADS 资产下载总时限按体积自适应（`asset_transfer_budget`）：旧实现固定
  `min(remaining, 120s)` 覆盖整个响应体读取，慢链路下几百 MB 的整周期
  CAMS 资产必然读不完，3 次重试全部撞同一上限后熔断（`ADS asset response
  read failed`）。现按保守吞吐 256 KiB/s 折算下限（512 MiB ≈ 34 min），
  仍受 remaining 预算封顶。
- 失败欠账自动补齐：上一轮真实下载失败且间隔已过后，即使发布探测暂未
  核验也再次尝试（`retry_after_failure`）；ADS 恢复可达后自动补齐失败
  周期，无需手动干预。探测失败（未消耗间隔）带 `probe_only` 标记不触发
  重试，避免上游不可达时 60s tick 空转放大；熔断语义不变。
- GFS/EC 并发下载（4 worker）+ 源内逐文件进度：每目标文件已有独立
  lock，并发安全；GFS 121 文件串行 ≈ 22 min → 4 并发 ≈ 6 min，EC
  41 文件 ≈ 32 min → ≈ 8 min。轮进度把本源百分比区间细分到文件粒度，
  长下载期间 UI 不再停在源起点不动。
- 修复地形下载历史白名单不同步已在 v1.9.5 交付；本轮新增 download_pool
  与超时预算的回归测试。
  Engine: adaptive ADS asset budgets, retry-after-failure (probe failures
  excluded via a probe_only marker), 4-worker concurrent GFS/EC downloads
  with per-file progress blended into the round percent.

**桌面（macOS）/ Desktop**

- 同步状态每 15s 自动刷新（设置页可见且引擎空闲时）：后台轮次、CAMS
  补齐、熔断状态变化不再依赖手动刷新；每源状态行新增上一轮实际耗时
  （elapsed_ms）。
- 应用启动时清理其它工作区的杂散 helper 轮：陈旧 launchd plist 指向旧
  workspace（如 /tmp 测试目录）时，杂散轮会以全源设置在错误工作区长期
  同步并与真实轮并行抢带宽；正式 helper 被终结后由 launchd 自动拉起。
- 说明：引擎 reqwest 已启用 `macos-system-configuration`，原生跟随系统
  代理（Clash 等），无需额外注入代理环境变量。
  Desktop: 15s live refresh for sync/helper status, per-round elapsed
  display, stale cross-workspace helper cleanup at startup.

## v1.9.5 (2026-11-21)

界面多语言 i18n（三端）+ 任务历史可追溯预测详情 + 引擎修复 + Windows token 补齐。
UI i18n across three platforms, task history tracing to forecast details,
engine fixes, and Windows token completion.

**界面多语言 / UI i18n**

- macOS 新增 L10n 轻量键值查找：语言偏好（跟随系统/中文/English）持久化
  到 UserDefaults，未覆盖的 key 回落中文原文；导航、任务历史整页、
  开始预测等高频字符串已接入（覆盖渐进扩展）。
- Android 全量接入 `stringResource`：`values/strings.xml`（中文默认）+
  `values-en/strings.xml`，覆盖工作台/结果卡片/历史/数据管理/设置全部
  页面（含引擎中文状态映射）；设置 → 通用新增「语言」选择，切换后重建
  立即生效。
- iOS L10n 同构接入：底部导航/工作台/准备面板/历史页/设置分类 +
  「语言」选择（`@AppStorage` 驱动整树刷新）。
- Windows 文案接入在后续版本跟进；新增 key 口径与 DESIGN.md
  「跨端文案逐字一致」一致。
  macOS gains a lightweight L10n lookup with task-history wiring; Android
  adopts string resources across all four pages with an English variant
  and a language picker; iOS mirrors the same L10n with an app-storage
  driven language picker. Windows follows in a later release.

**任务详情 → 预测详情 / Task history traces forecast details**

- 任务历史页选中已完成的预测任务时，经 `result_restore` 读取不可变结果
  快照（引擎侧 SHA256 校验，fail-closed），直接呈现该次预测的关键信息：
  双模型峰值指数/档位/最佳时刻/推荐窗口 + 结果摘要；快照过期或清理时
  给出可读说明。macOS 详情区、Android/iOS 任务详情卡同构实现；快照内容
  不可变，会话内按 task_id 缓存。
  Selecting a completed forecast task now reads its immutable result
  snapshot (SHA256-verified) and shows the key numbers and summary inline;
  expired snapshots render a readable notice.

**引擎修复 / Engine fixes**

- 修复地形区域下载被任务历史白名单拒绝（`method does not create
  workflow history`）：`desktop_runtime::begin_task` 与
  `TaskHistory::begin` 两份白名单不同步——runtime 侧已放行
  `terrain_download`、历史侧仍拒绝，GUI 地形卡报错且任务历史缺失该类
  任务；已同步白名单并加回归测试。
  Terrain region downloads were rejected by the task-history whitelist
  (the runtime side allowed `terrain_download` while the history side did
  not); the whitelists are now in sync with a regression test.

**Windows token 补齐 / Windows token completion**

- App.xaml 补齐 DESIGN.md v2 dark token：夜空蓝底三段（#080D17/#0D1423/
  #0A0F1C）、hairline 卡片边框（dark 白 8% / light 黑 6%）、状态徽标底色
  （success/danger 14%）、accent/渐变按主题拆分 Light/Dark 资源、
  卡片圆角 24（glass 视觉半径折算）与 chip 圆角 6。
  App.xaml completes the DESIGN.md v2 dark tokens: night-blue background
  triple, hairline card borders, 14% chip backgrounds, theme-split
  accent/gradient resources, card radius 24 and chip radius 6.

## v1.9.4 (2026-11-21)

UI 设计 B 批全量落地（B1 天空语义时段条 / B2 Windows token 对齐 / B3 品牌插画空态）+ 暗色夜空蓝修正。
Design batch B (sky-semantics timeline, Windows token alignment, branded
empty states) and dark theme night-blue correction.

**B1 天空语义时段条 / Sky timeline**

- 结果概览 hero 卡新增 SkyTimeline：渐变窗口区间条 + 最佳时刻圆点 +
  观测点时区倒计时（"最佳时刻 HH:mm · X 小时 Y 分后"）；跨午夜窗口
  自动归一化；无窗口数据时回退推荐窗口文字。
  Result hero card gains a SkyTimeline: gradient window bar + best-time
  dot + timezone-aware countdown; midnight-crossing windows normalised.

**B2 Windows token / Windows token alignment**

- Windows App.xaml accent 对齐 DESIGN.md v2：暖橙 #BD523D 替换默认
  #E63D5C，新增 FireSky token 资源（渐变端点/青绿/卡片圆角）。
  Windows App.xaml accent aligned to DESIGN.md v2 tokens.

**B3 品牌插画空态 / Branded empty states**

- 历史页与数据管理页空态统一为 BrandMarkScene：品牌标 + 双弧线轨道 +
  三颗星点（macOS/iOS Canvas 同构，Android CircularProgress+图标等效）。
  Empty states unified with BrandMarkScene across platforms.

**暗色主题修正 / Dark theme correction**

- 暗色底色从灰绿体系改为**夜空蓝黑**（hue 220-224°，暗环境下与暖橙
  accent 形成"夜空+暖光"叙事）；玻璃卡 dark tint 调整为夜蓝面板
  （层间 Δ+19 lum，上轮 Δ<1）；Android/iOS dark scheme 同步修正。
  Dark background switched from grey-green to deep night-blue
  (hue 220-224°); glass card dark tint adjusted to night-blue panel
  (Δ+19 lum, up from <1).

## v1.9.3 (2026-11-21)

UI 设计 B 批（B1 天空语义可视化 / B2 Windows token 对齐 / B3 品牌插画空态）+ 暗色主题夜空蓝修正。
Design batch B (sky-semantics timeline, Windows token alignment, branded
empty states) and dark theme night-blue correction.

**B1 天空语义时段条 / Sky timeline**

- 结果概览 hero 卡新增 SkyTimeline：渐变窗口区间条 + 最佳时刻圆点 +
  观测点时区倒计时（"最佳时刻 HH:mm · X 小时 Y 分后"）；跨午夜窗口自动
  归一化；无窗口数据时回退推荐窗口文字。
  Result hero card gains a SkyTimeline: gradient window bar + best-time
  dot + timezone-aware countdown; midnight-crossing windows are
  normalised; falls back to text when no window data exists.

**B3 品牌插画空态 / Branded empty states**

- 历史页与数据管理页空态统一为 BrandMarkScene：品牌标 + 双弧线轨道 +
  三颗星点（macOS/iOS Canvas 同构，Android CircularProgress 等效）。
  Empty states across history and data pages are unified with a
  BrandMarkScene (brand mark + dual orbit arcs + three star points).

**暗色主题修正 / Dark theme correction**

- 暗色底色从灰绿体系改为**夜空蓝黑**（hue 220-224°，暗环境下与暖橙
  accent 形成"夜空+暖光"叙事）；玻璃卡 dark tint 调整为夜蓝面板
  （层间 Δ+19 lum，上轮 Δ<1）；Android/iOS dark scheme 同步修正。
  Dark background switched from grey-green to deep night-blue
  (hue 220-224°), paired with the warm-orange accent; glass card dark
  tint adjusted to night-blue panel (Δ+19 lum, up from <1).
- Windows App.xaml accent 对齐 DESIGN.md v2（暖橙替换默认 #E63D5C）。
  Windows App.xaml accent aligned to DESIGN.md v2 tokens.

**其他 / Other**

- retention_lifecycle 并发 restore 测试放宽时序断言（慢 runner 上 cleanup
  先完成属合理语义），修复 CI flaky。
  retention_lifecycle concurrent restore test assertion relaxed for slow
  runners, fixing CI flakiness.

## v1.9.2 (2026-11-21)

数据管理类目扩展（A1）+ 毛玻璃卡片视觉（P3，QiuChenly AppStore 风格借鉴）。
Data-management category expansion (A1) and frosted-glass card visuals
(P3, borrowing from the QiuChenly AppStore style).

**数据管理类目 / Data categories**

- `inventory` 契约新增 `categories`：模型源之外的四类数据统计（卫星
  HSD、地形 SRTM、已发布报告、地图帧）+ 单点/区域结果缓存。
  The `inventory` contract gains `categories`: stats for satellite HSD,
  SRTM, published reports, map frames, and point/regional result caches.
- 手动删除 scope v2：`{"category": X}` 整类删除与 `{"category": X,
  "item": id}` 按项删除（卫星按扫描日、地形按瓦片名）；**map-frames
  删除时自动保护仍被存活快照引用的帧**（引用集来自任务历史快照扫描，
  保护项在预览 protected 中单独列出）；模型源周期删除契约保持兼容。
  Delete scope v2 supports whole-category and per-item deletion
  (satellite by scan day, SRTM by tile name); map frames referenced by
  live snapshots are automatically protected and listed separately.

**毛玻璃卡片 / Frosted-glass cards**

- 数据管理页全面卡片化：地形/库存/空态各为独立 `regularMaterial`
  毛玻璃卡（16pt 大圆角 + hairline），移除通栏 Divider；探测与地形卡
  同步升级；dark 主题卡片与背景层次实测 +13 lum（原 <1）。
  The data page is fully cardified: each block is an independent
  frosted-glass card (16pt radius + hairline), Dividers removed; dark
  theme card-vs-background separation measured at +13 lum.

## v1.9.1 (2026-11-21)

> 版本口径（2026-11-21 用户裁定）：**日常迭代一律 patch +1**（1.9.0 →
> 1.9.1 → 1.9.2…），仅重大功能里程碑才升 minor。避免一天内 minor 跳号。

UI 设计系统 P2 落地（docs/UI_DESIGN_REFRESH_2026-11-21 方案 D6/D7/D9）。
Design system P2 rollout (D6/D7/D9 of the refresh proposal).

- **历史行菜单化**（D9）：行尾三个图标按钮（恢复/重试/删除）收进单个
  「…」菜单（macOS Menu / iOS Menu / Android DropdownMenu），命中区 36，
  删除项红字隔离；三端快照验收通过。
  History rows collapse the restore/retry/delete icon buttons into a
  single "…" menu with the destructive item isolated (verified on all
  three platforms).
- **设置锚点导航**（D7）：macOS 设置 → 数据分类顶部新增锚点 chips
  （下载源/CAMS/连通性/同步/保留/目录），点击滚动直达，消除 5+ 屏长
  滚动；快照验收确认顺序为页头 → chips → 内容。
  macOS Settings → Data gains anchor chips for direct navigation.
- **空态品牌化**（D6）：历史页与数据管理页空态统一为品牌小图（24%
  透明度）+ 标题 + 说明；Android 用 WbTwilight 图标等价呈现。
  Empty states are unified with a subtle brand mark across platforms.
- 版本收敛 1.10.0（engine/engine-mobile/macOS/Android versionCode 14/iOS build 14）。

## v1.9.0 (2026-11-21)

UI 设计系统 P1 落地（docs/UI_DESIGN_REFRESH_2026-11-21 方案，纯视觉层）。
Design system P1 rollout (docs/UI_DESIGN_REFRESH_2026-11-21, visual only).

- 新增四端共享 DesignSystem：**主行动强调渐变**（暖橙→琥珀，dark/light
  两套，端点经视觉验收微调）、**状态徽标 StatusChip**（语义色 14% 底 +
  图标 + 文字，五态）、卡片 hairline 边框、深色页面底渐变去紫修正
  （青绿同族）。
  Shared DesignSystem on all four platforms: accent gradient for primary
  actions, StatusChip (semantic 14% background + icon + text, five
  states), card hairline border, and a purple-free dark page gradient.
- 替换点：工作台「开始预测」主按钮渐变；任务历史与预检行状态徽标；
  Android/iOS 主按钮渐变与历史徽标。纯视觉层——功能行为与文案口径
  逐字不变。
  Applied to the workbench CTA, task-history/preflight rows, and mobile
  equivalents; purely visual, copy identical.
- 设计 token 与组件规范沉淀于 DESIGN.md（v2，Google Labs design.md
  格式，lint errors=0），四端 UI 迭代的单一事实来源。
  Tokens and component specs live in DESIGN.md (v2, Google Labs
  design.md format, lint errors=0) as the single source of truth.

## v1.8.1 (2026-11-21)

瓦片下载可用性修复与数据目录口径（走查实测发现）。
Tile download usability fixes and the data-directory ruling (found by
hands-on walkthrough).

**瓦片下载 / Tile download**

- 修复 GUI 启动场景下瓦片下载挂起/失败：engine 的 reqwest 关闭了默认
  features 导致 macOS SystemConfiguration 系统代理不可用——GUI 启动
  （Launchpad/Finder，无环境变量代理）时直连瓦片 CDN 直到超时。开启
  `macos-system-configuration` 特性后，GUI 场景遵循系统代理（Clash 等
  自动设置），实测无环境变量下 N30E120 下载成功。
  Fixed tile downloads hanging when launched from GUI: the engine's
  reqwest disabled default features, losing macOS SystemConfiguration
  proxy support. With `macos-system-configuration` enabled, GUI launches
  follow the system proxy; verified downloading N30E120 without any env
  proxy.
- 海拔 `auto` 本地命中增加坏瓦片容错：瓦片文件存在但采样失败（损坏/
  尺寸异常）时视为未命中继续 open-meteo 兜底，不再让整个 metadata 失败。
  `auto` local-hit now tolerates a corrupt tile (read failure counts as a
  miss and falls through to the provider) instead of failing metadata.

**数据目录口径 / Data directory ruling**

- 数据目录固定在系统默认位置（用户裁定：不再支持设置）：macOS 设置页
  移除路径输入框与「选择目录」，改为只读展示 +「在访达中打开」；旧版本
  遗留在 UserDefaults 的 workspace 覆盖一律忽略（该残留曾让临时目录
  长期覆盖系统默认）；开发/运维仍可用 FIRESKY_WORKSPACE 环境变量覆盖。
  The data directory is fixed at the system default (user ruling): the
  macOS settings page drops the path editor in favor of a read-only
  display plus "Reveal in Finder"; stale UserDefaults workspace overrides
  are ignored; FIRESKY_WORKSPACE remains for developers.

**任务历史分页 / Task history pagination**

- 引擎 `task_history` 支持 `before` 游标（RFC3339 校验），响应新增
  `has_more`/`next_cursor`；三端历史页底部新增「加载更早任务」，超过
  单页上限的记录不再不可见（此前 macOS 实测 117 条中 17 条不可达）。
  `task_history` gains a `before` cursor with `has_more`/`next_cursor`;
  all three platforms offer "load older tasks" so records beyond the
  first page are reachable again (17 of 117 were unreachable).

## v1.8.0 (2026-11-21)

海拔来源简化（本地 SRTM 优先）与预测日期限制（用户裁定）。
Elevation-source simplification (local SRTM first) and forecast date
limits (user ruling).

**海拔来源 / Elevation source**

- `auto` 语义反转为**本地 SRTM 瓦片优先**（离线命中、毫秒级、不联网），
  未下载瓦片时走 open-meteo，HTTP 失败且允许下载时落回 SRTM 下载发布；
  命中即返回 `local-timezone+srtm`，与 `metadata` 响应 source 一致。
  `auto` now prefers the locally cached SRTM tile, falls back to
  open-meteo, and downloads the tile only when the provider fails and
  downloads are allowed.
- 四端设置页移除「海拔来源」三档选择（默认逻辑即所需行为，无需设置）；
  契约 `auto/http/srtm` 保留（payload 仍透传 `elevation_source=auto`，
  高级用户可继续用环境/请求级覆盖）。设置分类从四类简化为三类
  （通用/数据/高级）。
  The three-mode picker is removed from all four platform settings pages
  (three categories now); the contract stays and still forwards
  `elevation_source=auto`.
- 引擎测试重写覆盖新语义（本地命中优先 / provider 兜底 / HTTP 失败下载
  SRTM / 禁止下载明确报错不冒充）。
  Engine tests rewritten for the new semantics.

**预测日期限制 / Forecast date limits**

- 旧日期（早于本地时区"今天"）**仅使用本地缓存**：prepare 链跳过全部
  下载并返回 `cache-only`，预检 datasets 标注 `past-local-cache-only`
  （UI 缺数提示加"旧日期仅本地缓存"前缀）；绝不重新下载老数据。
  Past dates use local cache only: the prepare chain skips every
  download, preflight rows are annotated, and old data is never
  re-downloaded.
- CAMS 时效窗口（**5 天**，本地时区口径）：超出窗口的日期在预检入口
  明确拒绝（"CAMS 全球大气数据仅覆盖未来 5 天内的日期"），不进入任何
  下载或计算路径；GFS/EC 归档不受此限制。
  CAMS coverage window (5 local-timezone days): beyond-window dates are
  rejected explicitly at preflight entry and never enter download or
  compute paths; GFS/EC archives are unaffected.
- 新增 `date_policy` 契约函数（Past/InWindow/BeyondCams，时区感知，
  `FIRESKY_CONTEXT_NOW_UTC` 可注入基准）与单元测试。

## v1.7.0 (2026-11-21)

数据布局可见化与迁移（方案 §8 阶段 B）：工作区直接使用可见分类目录。
Visible data layout with migration (phase B, §8 of the redesign).

**可见布局 / Visible layout**

- 新增统一路径解析层（engine `paths.rs`）：显式 `FIRESKY_*` 环境变量永远
  优先（开发者/运维选择，不参与迁移），其余按工作区代际取默认——
  Legacy（存在 `.cache`/`.firesky`）继续旧路径完全兼容读写，Visible
  （写入 `data-layout-v1.json` 标记或全新工作区）使用可见目录：
  `gfs/`、`ecmwf/`、`cams/`、`srtm/`、`himawari-hsd/`、`locations.json`、
  `profiles/`、`map-frames/`、`point-forecasts/`、`regional-forecasts/`、
  `reports/`（原 `reports/web` 上移一层）、`settings/`、`state/tasks`。
  A single resolver (engine `paths.rs`) now owns every data path: explicit
  `FIRESKY_*` env vars always win (never migrated), otherwise the
  workspace generation decides — Legacy stays fully compatible, Visible
  uses user-facing category directories marked by `data-layout-v1.json`.
  移动端宿主（engine-mobile）通过 `fsm_start` 注入的显式环境变量锁定
  路径，不受布局改动影响。
  Mobile hosts pin paths via explicit env injection, unaffected.
- 全部默认路径消费者接入统一解析：desktop_runtime（库存/位置/SRTM/
  报告/单点/区域/地图帧/任务历史）、native_data、cache_retention、
  desktop_sync（同步设置与状态）、retention_settings、desktop_profiles。
  Every default-path consumer is wired to the resolver.

**迁移 / Migration**

- 新增 `data_layout_status` / `data_layout_migrate` 契约：状态预览
  （代际、14 项映射的存在性/文件数/体积、env 覆盖清单、忙闲）、迁移
  执行（同卷 rename 逐项移动，冲突立即整单逆序回滚；`reports/web →
  reports` 父目录壳三步上移；成功写入标记；`.cache`/`.firesky` 残壳
  保留由用户确认后清理）。迁移独占计算与同步锁；完成后标记
  `requires_restart`，UI 自动重连引擎通道。
  New layout contracts: a status preview and a migrate executor
  (same-volume renames, full rollback on any conflict, a three-step
  lift for the `reports/web` parent shell, marker write, residual shells
  kept for user cleanup). Migration takes the compute+sync locks and
  marks `requires_restart`; the UI reconnects automatically.
- macOS 设置 → 数据 → 数据目录新增迁移入口：Legacy 提示 + 迁移按钮
  （忙时禁用）+ 确认弹窗（列出待迁移条目数/文件数/体积）+ 结果消息。
  macOS Settings → Data → Data Directory gains the migration entry with
  a confirmation summary and result messages.

## v1.6.1 (2026-11-21)

发布前全流程走查（模拟真实用户体验）发现的问题修复。
Fixes surfaced by a full pre-release walkthrough (simulated real-user flows).

**macOS 安装引导 / macOS install flow**

- 修复 DMG 引导「安装到应用程序」后应用不自动重启：`openApplication` 会
  被 LaunchServices 指向同 bundle id 的现有实例（且 async 版本在同步上
  下文中被丢弃）；改为独立接力进程在旧实例退出后再打开新实例。
  Fixed the DMG-guided install not relaunching: LaunchServices pointed
  `openApplication` at the still-running instance and the async variant
  was discarded; a detached relay process now opens the installed copy
  after the old instance quits.
- 走查路径：下载 Release DMG → 校验 SHA256 → Finder 式挂载 → /Volumes
  双击启动 → 确认弹窗 → 安装 → 自动重启，全链通过。
  Verified end-to-end: download, checksum, mount, launch from volume,
  confirm, install, auto-relaunch.

**地形下载反馈 / Terrain download feedback**

- 修复下载完成消息被 `loadTerrain` 刷新吞掉（双端）：状态刷新成功不再
  清空刚设置的完成消息，仅失败时覆盖。
  The completion message is no longer swallowed by the inventory refresh
  on both platforms; refresh now only overwrites on failure.
- Mock 通道补齐 `terrain_inventory` 的 `estimate_global`（按 bounds 计算
  候选数/已有/估算体积，口径同真引擎），区域确认框不再显示「候选 0 块」。
  Mock transports now implement `estimate_global` with bounds-aware
  candidate counts and size estimates, matching the real engine.

## v1.6.0 (2026-11-21)

Android / iOS 与 macOS 功能对齐（2026-11-20 方案阶段 A/C/D 移动端落地）。
Android and iOS parity with macOS (mobile slice of the 2026-11-20 redesign,
phases A/C/D).

**任务历史 / Task history**

- 双端新增独立「任务历史」页：列表 + 详情（事件时间线，点击行展开）、
  行内恢复已发布结果 / 恢复参数并重新检查 / 删除记录三个动作；删除沿用
  macOS 口径——只删状态与事件，不删报告与数据；协议校验（task_id 长度/
  16 进制、状态枚举、事件 seq 单调）与桌面一致。
  Both mobile apps gain a standalone Task History page: list plus detail
  (event timeline via row tap), inline restore-result / restore-params /
  delete-record actions; deletion only removes status and events. Protocol
  validation mirrors the desktop.
- Android 底部导航扩为 4 项（工作台/数据管理/任务历史/设置）；iOS 底部
  标签扩为 4 项并移除数据页红点徽标（与 macOS 中性化口径一致）。
  Android bottom navigation and iOS tab bar both expand to four entries;
  the iOS data-tab badge is removed, matching the macOS neutral probe
  presentation.

**数据管理 / Data management**

- Android 新增数据管理页；iOS 数据页按 macOS 口径改造：库存（周期展开）
  + 按周期/整源手动删除（`data_delete_preview`/`execute`：确认框展示
  候选数/预计释放/占用跳过说明，预览过期不静默扩大）+ 地形区域下载卡
  （区域预设选择 → 估算确认 → 批量进度/取消续传）。
  Android gains a Data Management screen; the iOS data page is reworked
  to macOS parity: inventory with per-cycle/whole-source manual deletion
  (preview/execute contracts with stale-preview rejection) and a terrain
  region-download card (presets, sampled estimate confirmation, aggregate
  progress with cancellation and resume).

**设置分类 / Settings categories**

- 双端设置拆分类（macOS SettingsCategory 同构）：通用（主题）/ 数据
  （下载源 + CAMS + 下载连通性）/ 位置与海拔（海拔来源）/ 高级（引擎
  通道 + 沙箱路径）；切换分类保留表单草稿。
  Settings are split into General / Data (source + CAMS + probe) /
  Location & Elevation / Advanced on both platforms, with drafts
  preserved across category switches.

**夹具 / Fixtures**

- 移动端截图夹具：Android 沿用 `FIRESKY_NATIVE_PAGE`；iOS 新增
  `SIMCTL_CHILD_FIRESKY_PAGE`（初始页）与 `SIMCTL_CHILD_FIRESKY_TRANSPORT`
  （强制 mock 通道），便于无 UI 点按的模拟器验收。
  Mobile screenshot fixtures: iOS gains `SIMCTL_CHILD_FIRESKY_PAGE` and
  `SIMCTL_CHILD_FIRESKY_TRANSPORT` env injection (Android already had
  `FIRESKY_NATIVE_PAGE`).
- iOS `ObservationDate` 新增 ISO8601 时间戳解析（兼容小数秒），修复任务
  时间戳解析。
  iOS `ObservationDate` gains ISO8601 timestamp parsing (fractional-second
  tolerant).
- Mock 通道（双端）补齐 task_history / task_events / task_forget /
  result_restore / data_delete / terrain 契约，无引擎库环境可驱动新页面
  全链路。
  Both mock transports now cover the history/delete/terrain contracts.

## v1.5.0 (2026-11-21)

应用内更新逻辑（GitHub Releases 检查 → 下载 → 校验 → 自动安装）。
In-app software update flow (check GitHub Releases, download, verify,
install automatically).

**软件更新 / Software update**

- 新增设置 → 通用「软件更新」：检查更新、发现新版本时显示版本号与发布
  说明（折叠）、下载进度与取消；启动后自动静默检查（默认开，可关），
  发现新版本时侧栏「设置」入口显示绿色徽标。
  Settings → General gains a "Software update" block: check for updates,
  release notes (collapsed) and download progress with cancellation; a
  silent check runs after launch (on by default, toggleable) and a green
  badge appears on the sidebar Settings entry when a new version exists.
- 下载完成后自动执行 SHA256SUMS.txt 完整性校验，随后挂载 DMG 拷贝安装
  到「应用程序」（旧版本先入废纸篓）并自动重启；校验失败或无写权限时
  给出明确提示与手动安装指引。下载/检查走 URLSession（系统代理；源码
  运行时遵循环境代理变量）。
  After download the SHA256SUMS.txt checksum is verified, then the DMG is
  mounted, copied into /Applications (previous install trashed) and the
  app relaunches automatically; checksum or permission failures explain
  manual installation. Checking and downloading use URLSession (system
  proxy settings; environment proxy variables honored for dev runs).
- 版本比较/资产名匹配/架构探测/release 解析/校验和行解析为纯函数，进
  入 Swift fixture 门禁（UpdaterChecks）。
  Version comparison, asset matching, architecture detection, release
  parsing and checksum-row parsing are pure functions covered by the
  new UpdaterChecks Swift fixture gate.
- JSONObject typealias 抽到共享 JSONTypes.swift（主 target 与 fixture
  共用）。
  The JSONObject typealias moved to shared JSONTypes.swift.

## v1.4.0 (2026-11-21)

DMG 安装引导（拖拽 + 自助移动）+ 地形区域下载预设。
DMG install guidance (drag-to-Applications plus self-install prompt) and
region presets for terrain download.

**macOS 安装体验 / macOS install experience**

- DMG 现在内置 `/Applications` 符号链接：Finder 打开即是经典的拖拽安装
  窗口；打包冒烟新增挂载校验（应用可访问 + 符号链接指向正确）。
  The DMG now ships an `/Applications` symlink next to the app, so Finder
  opens the classic drag-to-install window; bundle smoke verifies the
  layout by mounting the image.
- 从挂载的磁盘映像双击启动时，应用主动提供安装引导：「应用程序」已有
  相同或更新版本时提供打开已装版本；否则拷贝安装（旧版本先移入废纸篓）
  并重新打开；无写权限时提示手动拖拽。快照/夹具与常规路径不受影响。
  Launching from a mounted image now offers self-install: open the
  already-installed copy when it is same-or-newer, otherwise copy-install
  (older install goes to Trash first) and relaunch; a permission failure
  explains manual drag-install instead of failing silently.

**区域地形下载 / Region terrain download**

- 下载范围从"全球"细化为区域预设（用户口径）：中国、东亚、东南亚、亚洲、
  欧洲、北美、南美、非洲、大洋洲、全球，均为覆盖矩形直接映射引擎
  `bounds`；确认框按所选区域展示候选数/已有/抽样估算体积。全球保留为
  预设之一。
  Download scope gains region presets (China, East Asia, Southeast Asia,
  Asia, Europe, North America, South America, Africa, Oceania, Global);
  each maps to an engine `bounds` rectangle and the confirmation dialog
  shows per-region candidate counts, existing tiles and the sampled size
  estimate. Global remains one of the presets.
- `terrain_inventory` 估算接口支持 `bounds`（区域预设复用同一抽样路径），
  焦点瓦片改为可选（估算请求不必带坐标）。
  The `terrain_inventory` estimate honors `bounds`, and the focused tile
  became optional (estimate requests need no coordinates).

## v1.3.0 (2026-11-21)

数据管理手动删除 + 全球 SRTM 地形下载（引擎契约 + macOS 接入）。
Manual data deletion and global SRTM terrain download (engine contracts,
wired into macOS).

**数据管理 / Data management**

- 新增 `data_delete_preview` / `data_delete_execute` 契约：按库存周期键或
  整源删除（UI 不传磁盘路径）；预览冻结候选集（路径+大小+mtime 身份哈希），
  执行时重算校验，过期即拒绝——确认过的范围不会静默扩大。下载锁
  （flock 核验）占用中的文件跳过并单独报告；GRIB 连同索引/元数据 sidecar
  整组删除；报告、快照与任务记录不受影响。
  New `data_delete_preview` / `data_delete_execute` contracts: delete by
  inventory cycle key or whole source (no disk paths from the UI). The
  preview freezes the candidate set behind an identity hash; execute
  re-derives it and rejects stale previews so a confirmed scope can never
  silently grow. Flock-verified download locks defer busy files, GRIBs
  delete together with their index/metadata sidecars; reports, snapshots
  and task records are untouched.
- macOS 数据管理页：每个周期与每个数据源新增删除入口，确认框显示
  具体范围、文件数与预计释放空间；执行后显示已删除/跳过/失败/实际
  释放并刷新库存。
  The macOS data page gains per-cycle and per-source delete actions with
  a confirmation showing the exact scope, file count and estimated
  space; results report deleted/skipped/failed/actual freed bytes.

**全球地形下载 / Global terrain download**

- `terrain_download` 支持全球批量模式（用户口径：下载即全球，不是单点）：
  枚举全部候选瓦片（默认整个 SRTM 覆盖域，支持 bounds 注入），跳过已
  有瓦片（断点续传），4 并发下载，服务端 404 归类为缺失而非失败；
  `terrain_inventory` 提供按 Content-Length 头抽样的体积估算（候选数/
  已有/预计 GB），确认框展示后再开始。Skadi 数据集对海洋也有小空值
  瓦片，因此全球下载通常覆盖全部候选（抽样估算因海陆混合可能偏低，
  以运行时用量为准）。下载不占用计算锁；磁盘空间护栏（启动前估算
  校验 + 运行中低于 2 GB 自动停止）保留已完成瓦片。
  `terrain_download` gains a global bulk mode: it enumerates every
  candidate tile (whole SRTM coverage by default, bounds injectable),
  skips existing tiles (resumable), downloads with bounded concurrency,
  and classifies provider 404s as absent rather than failures;
  `terrain_inventory` adds Content-Length-header-sampled size estimates
  shown in the confirmation dialog before starting. The Skadi dataset
  also ships small void tiles over oceans, so a global run typically
  downloads every candidate; bulk runs hold no compute lock and a
  free-disk guardrail (pre-start estimate check plus a 2 GB runtime
  stop) preserves finished tiles.
- macOS 数据管理页「地形 SRTM」面板：主按钮「下载全球地形数据」（确认
  候选/体积/已有后开始），批量进度显示总体百分比、已下载/缺失/失败/
  已有计数与当前瓦片；「仅当前地点」保留为次级入口。取消可从任务
  历史页查看（地形下载记录为任务）。
  The macOS terrain panel makes "download global terrain" the primary
  action behind the estimate confirmation, shows aggregate progress
  (percent, downloaded/absent/failed/existing, current tile), and keeps
  point download as a secondary action; runs appear in Task History.

**其他 / Other**

- SRTM 瓦片下载改用遵循环境代理的数据面 HTTP client（与 ADS 同一口径），
  修复需要代理的网络下直连 S3 挂起、整请求超时失败的问题；无代理环境
  行为不变。
  SRTM tile downloads now use a data-plane HTTP client that honors the
  environment proxy (the established ADS rule), fixing hangs and
  whole-request timeouts on networks that require the proxy; proxy-less
  environments are unchanged.
- 下载瓦片尺寸以真实 gzip 边界校验（仅接受两种已知 SRTM 维度），取消
  响应以 64 KiB 分块为上界；`tile_count`/`tiles_truncated` 让大规模
  本地清单不再膨胀 JSON。
  Tile acceptance validates the real gzip bounds (only the two known SRTM
  dimensions), cancellation is bounded by one 64 KiB chunk, and terrain
  inventory caps the tiles list (`tile_count`/`tiles_truncated`).

## v1.2.0 (2026-11-20)

macOS 信息架构重构：任务历史独立页面 + 设置分类拆分 + 数据管理瘦身。
macOS information-architecture rework: standalone Task History page,
categorized Settings, and a slimmer Data Management page.

**macOS 信息架构 / macOS information architecture**

- 任务历史成为独立侧栏页面（`Page.history`，⌘5）：左列表 + 右详情区，
  新增「全部 / 主动任务 / 后台同步」筛选；行内直接提供恢复结果、恢复
  参数并重查、删除记录三个动作；详情区含状态、原始 UTC、进度与完整
  事件时间线。不再嵌在数据页底部。
  Task History is now a standalone sidebar page (⌘5) with a list/detail
  split, an all/active/background-sync filter, and inline restore/
  retry/delete actions; details show status, raw UTC, progress, and the
  full event timeline instead of living at the bottom of the data page.
- 设置拆分为四类：通用（主题）、数据（下载源 / CAMS / 下载连通性 /
  后台同步与助手 / 存储与保留 / 数据目录）、位置与海拔（海拔来源，
  移除冒充配置的「当前实际来源」）、高级（自定义引擎路径）。切换分类
  保留表单草稿；CAMS 提醒跳转直接落位到「数据」并展开教程。
  Settings is split into General / Data / Location & Elevation /
  Advanced; drafts survive category switches, and the CAMS onboarding
  alert jumps straight to the Data category with the tutorial expanded.
- 数据管理页瘦身：移除嵌入的下载连通性卡片与「立即同步」（随同步配置
  迁入「设置 → 数据」），顶部显示实际数据目录并提供「同步设置」跳转；
  库存仅统计模式数据时明确标注口径。
  The Data Management page drops the embedded probe card and "sync now"
  (moved to Settings → Data), shows the resolved data directory up
  front, links to sync settings, and states that totals cover the model
  datasets only.
- 顶栏按页面生成：设置 / 数据管理 / 任务历史不再借用预测地点（修复
  设置页误显示「杭州 · 坐标」），删除装饰性日期 chip；数据侧栏红点
  移除（探测状态在设置内中性呈现）。
  The topbar no longer leaks the forecast location onto Settings /
  Data / History (fixes "Hangzhou · coordinates" appearing in
  Settings), drops the decorative date chip, and removes the sidebar
  probe badge (probe state is presented neutrally in Settings).

**发布 / Release**

- 版本收敛 1.2.0（engine / engine-mobile / macOS / Android versionCode 4 /
  iOS build 4 一致；SemVer minor：UI 信息架构变更）。
- 本地验收 macOS arm64：`cargo build` 引擎 1.2.0、Swift 构建 + FFI/
  夹具/打包冒烟全绿；数据管理 / 任务历史 / 设置三页快照视觉验收通过
  （无坐标泄漏、筛选与分类栏齐全、无破版）。

## v1.1.1 (2026-11-20)

海拔来源三档 + macOS 体验修复 + 同步助手卸载修复。
Elevation source modes, macOS UX fixes, and the sync-helper uninstall fix.

**海拔来源 / Elevation source**

- 新增 `elevation_source` 三档契约（engine `location.rs`）：`auto`（默认，
  HTTP 优先、SRTM 兜底）、`http`（仅 open-meteo，失败显式报错不静默落
  SRTM）、`srtm`（跳过 HTTP，本地时区 + SRTM 瓦片，可离线）。
  New `elevation_source` contract: `auto` (default, HTTP first with SRTM
  fallback), `http` (open-meteo only, explicit error on failure), `srtm`
  (fully local timezone + SRTM tiles, works offline).
- macOS / Android / iOS / 共享 Web 四端设置页均可选择并持久化该档位，
  随 metadata 与预测准备请求下发；引擎严格校验非法取值。
  Selectable and persisted in Settings on macOS / Android / iOS / shared
  Web; forwarded with metadata and prepare payloads; invalid values are
  rejected by the engine.

**macOS 体验 / macOS UX**

- 结果标题跟随结果的原始参数而非当前表单；参数变更后旧结果保留，标注
  「参数已变更」并提供一键重算；恢复历史结果先回填原始参数。
- 任务运行中不再锁死切页/表单/搜索：⌘1-4 切页可用，顶栏常驻进度与取消；
  搜索/定位走独立轻量状态，不占用全局 busy。
- 收藏支持右键删除、带坐标命名、空态引导；会话持久化上次地点/日期/模式；
  时间统一本地时区展示（UTC 进 help）；任务历史行标题去重、后台同步轮次
  默认折叠；错误全文可见可复制；保存失败保留草稿；卸载助手与任务运行中
  退出均需显式确认；未预测状态不再误显示预报家族标签。
- Results keep their original parameters (title, restore, stale badge with
  one-click recompute); navigation/forms/search stay usable while tasks
  run; favorites delete/coordinate naming/empty-state guidance; session
  persistence; local-timezone timestamps; task-history dedup with folded
  background sync rounds; full copyable errors; drafts kept on save
  failure; explicit confirmations for helper uninstall and quit-while-
  running; correct "not forecast yet" labeling.

**同步助手 / Sync helper**

- 修复卸载后台助手后在途同步仍存活的问题：卸载（及安装自愈）时按工作区
  精确终止 `data_sync_tick` 引擎子进程（SIGTERM → 宽限 → SIGKILL），
  释放同步锁；应用内同步不受影响。
  Uninstalling (and install self-heal) now terminates in-flight helper
  `data_sync_tick` engine rounds for the workspace (SIGTERM, grace period,
  then SIGKILL), releasing the sync lock.
- 同步锁竞争错误附带持锁进程 PID；应用文案中性化为「另一轮数据同步正在
  进行（应用内同步或后台助手）」，不再把应用内同步误报为后台助手。
  Lock-busy errors now name the holder PID; the app uses neutral wording
  instead of misattributing in-app sync rounds to the helper.

**发布 / Release**

- 版本收敛 1.1.1（engine / engine-mobile / macOS / Android versionCode 3 /
  iOS build 3 一致；SemVer patch：修复与小型体验增强）。
- 多平台构建与回归交由 GitHub Actions（`native-desktop.yml` macOS
  arm64/x86_64 矩阵 + `ci.yml` 回归）；本地验收 macOS arm64：引擎
  `cargo test --lib` 501 passed / 0 failed / 3 ignored，Swift 构建 +
  FFI/夹具/打包冒烟全绿，共享 Web `npm test` 158 pass；海拔三档实测
  （srtm 本地瓦片 / http 在线 / auto）路由正确。
  Multi-platform builds/regression run on GitHub Actions; local macOS
  arm64 acceptance: engine 501 tests passed, Swift build + FFI/fixture/
  bundle smokes green, shared Web 158 tests passed, live three-mode
  elevation routing verified.

## v1.1.0 (2026-11-20)

移动端与 Docker 正式版：Android/iOS 双原生客户端与 Docker 镜像首次发布。
First mobile & Docker release: native Android/iOS clients and the Docker image.

**新模块 / New modules**

- **Android**（Kotlin/Compose + JNI）：`engine-mobile` 真引擎接线（手工 C ABI
  `fsmobile.h` + JNI shim，D2 裁定路线）；ecCodes definitions 完整树随 assets
  打包、首启解包到 filesDir；默认传输 mock → ffi（设置页保留 mock 切换）；
  自签签名 release APK（arm64-v8a，minSdk 26）。本地模拟器 instrumented
  全链 + 与桌面帧级 parity + kill-restart 会话恢复验收通过（测试计数见发布
  门禁日志，证据归档 output/）。
- **iOS**（SwiftUI）：definitions 进 Bundle（`Resources/eccodes/definitions`
  文件夹引用，测试 bundle 优先，消除宿主 env 注入假阳性）；默认传输 ffi；
  模拟器 `xcodebuild test` 全绿（含新增 kill-restart 恢复测试，计数见发布
  门禁日志）；无签名 device IPA 供 AltStore/Sideloadly 免费 Apple ID 自签
  侧载（7 天有效）。地图为 MapKit 原生（D1 裁定）。
- **Docker**：三阶段镜像以 Release 资产 tarball 分发
  （`FireSky-1.1.0-docker-arm64.tar.gz`，linux/arm64 本地构建 + 冒烟通过；
  amd64 可源码构建；本版暂未发布 GHCR）。

**引擎 / Engine**

- 修复全部编译警告：去除多余 `mut`、仅测试引用函数加 `#[cfg(test)]`、serde
  `deny_unknown_fields` 契约字段标注 `#[allow(dead_code)]`；零行为变化。
  `cargo test --release` 491 passed / 0 failed / 3 ignored。

**会话恢复 / Session restore**

- 移动双端对齐 macOS `result_restore` 语义：hello → task_history → 最近可
  恢复 forecast → 恢复 result 与 location/date/phenomenon 参数（gfs 缺失回退
  ec），守 busy/generation，不覆盖进行中会话；杀 App 重启自动恢复上次结果。

**发布 / Release**

- 版本收敛 1.1.0（engine / engine-mobile / macOS / Android / iOS 一致；
  SemVer minor：新增 Android/iOS/Docker 模块）。
- 载荷：`FireSky-1.1.0-macos-arm64.dmg`、`FireSky-1.1.0-macos-x86_64.dmg`
  （沿用 v1.0.0 门禁）、`FireSky-1.1.0-android-arm64.apk`、
  `FireSky-1.1.0-ios-unsigned.ipa`、`SHA256SUMS.txt`、Docker tarball（兜底）。
  安装指引（Gatekeeper xattr / Android 未知来源+同 key 覆盖 / iOS 自签 7 天 /
  docker run）见 README「下载安装 / Releases」。
- 平台策略（2026-11-20 用户裁定）：Windows 正式包后续在 Windows 机器构建
  （源码与 CI 验证保留）；Linux 不再作为发布目标（GTK4/FFI 代码保留）。
- 已知限制：移动端 v1 仅单点预测（无区域/实况）；Android 地图延后（坐标/
  收藏输入）；iOS 真机蜂窝下载验收待硬件；definitions 约 131 MB 待裁剪；
  macOS ad-hoc 签名（无 Developer ID/公证，首次打开需手动放行）。

## v1.0.0 (2026-11-20)

首个原生正式版：macOS SwiftUI/AppKit + Rust FFI 单引擎。
First native major release: macOS SwiftUI/AppKit with a single Rust engine.

2026-11-20 正式发布（GitHub Release `v1.0.0`，双架构 DMG）；2026-11-15
完成发布模拟预演。

**架构 / Architecture**

- 正式产品为 macOS 原生 `.app`（SwiftUI/AppKit + `libfiresky_engine.dylib`
  ABI v1）；Python/PySide/Tauri 旧栈已全部退役删除，正式包不含 Python，
  不因 FFI 缺失静默回退。
- 点、区域、实况统一 `check -> publications -> prepare -> forecast` 工作流；
  区域独立城市排名、冻结结果剖面、任务历史/回放/恢复、后台同步助手。
- 内置资源包（695 城市目录 + 时区数据，sha256 清单审计）；资源缺失硬失败。

**数值与性能 / Numerics & performance**

- 时间缓存单位/键一致性修复；新增 opt-in consistent/exact 时间键模式
  （默认 quantized-120s 不变）。
- 全国 0.25° 批量（36,685 点 / 365,794 样本）：共享 motion 缓存、单层快
  路径、NEON blocking、统一投影排序等已落地；4 核忙机 wall ≈ 551s、峰值
  ≈ 3.25 GiB（< 4 GiB 门槛）。位级一致门槛下精确复用已审计穷尽
  （见 docs/archive/ALGORITHM_AUDIT_2026-11-15.zh-CN.md）。
- 近似光路模板缓存保持 opt-in（实测 4 核 CPU -18.4%，但改变 10.6% 点的
  最佳时刻步，未获容差审批，默认关闭）。

**跨平台与移动 / Cross-platform & mobile**

- Native Desktop CI 首次全绿（run 44571959210 @ f341ef8，10 jobs）：
  macOS arm64/x86_64（DMG + hdiutil 校验 + FFI bundle 冒烟）、Windows
  WinUI x64/ARM64（编译 + 产物验证：exe/引擎 DLL/资源清单/无 Python）、
  Linux GTK4（构建 + FFI smoke）、Linux FFI amd64/arm64、Docker
  amd64/arm64 构建 + 运行时冒烟、原生资源契约。
- 区域单模型契约三端对齐 macOS：Linux GTK/WinUI/Web 区域页改为 GFS/EC
  单选（引擎拒绝区域 `model_source:"both"`），回放恢复同步对齐。
- MN1 移动里程碑：`engine-mobile` 承载桌面同源 `serve_runtime`；iOS
  模拟器全链路 GFS+EC 真实解码、预置缓存零网络、与桌面帧级 parity；
  Android `libengine_mobile.so` 仅依赖系统库。MN2/MN3（Android 全链路、
  真机与 definitions 打包）进行中，见 `docs/MOBILE_NATIVE_PLAN.md`。

**正式发布 / Release**

- 发布流程与证据：`docs/RELEASE_MACOS.zh-CN.md`；模拟预演记录
  `docs/RELEASE_V1_SIMULATION_2026-11-15.zh-CN.md`。
- 载荷：`FireSky-1.0.0-macos-arm64.dmg`（本地构建，全门禁通过）与
  `FireSky-1.0.0-macos-x86_64.dmg`（CI Intel runner 构建 + 冒烟），同源码
  f341ef8；`SHA256SUMS.txt` 随 Release 发布。
- 门禁（2026-11-20）：Rust 491 passed / 0 failed / 3 ignored + 集成
  4+2+4；pytest 契约 38 passed / 1 skipped；clean-machine/冷启动/bundle
  冒烟 4/4；离线 flow ×3 + UI 回放 ×3（deny network*）全过；双 DMG
  hdiutil verify + 挂载校验（版本/架构/codesign/资源清单）。
- 已知限制：ad-hoc 签名（无 Developer ID/公证，首次打开需手动放行，见
  发布文档）；Windows/Linux 真机交互式 UI 验收与正式安装包未完成；
  macOS Intel 真机验收未完成（CI Intel 构建+冒烟已过）；空闲受控性能
  窗口未获得。

**清理 / Cleanup**

- 历史计划/迁移/退役文档移入 `docs/archive/`；删除误生成 `-q/` 目录、
  `desktop/` 空壳与重复文档副本；旧 UI 实验产物移出 `dist/`。
- 发布前精简（2026-11-16）：24 个历史 output 目录（约 10 GB）与
  `engine/target-profile`（1.7 GB）移入废纸篓；15 个开发期 bench/audit
  examples 删除（不参与 release 构建，CI 无引用）；归档文档链接修正。
  测试套件（cargo test / pytest / Swift 夹具 / CI 冒烟脚本）保留为
  质量门禁，不进入发布包。

## v0.1.1 (2026-11-07)

首次发布后的修正与改进。Fixes and improvements since v0.1.0.

**修复**

- EC 单点：`ecmwf-opendata` 依赖未声明（新增 `ec` extra）；下载清单补
  2t/2d 地表温/露点（部分时效公开数据不发布，按可选增强处理，缺失时
  LCL 云底自动回退），EC 剖面输出字段集与 GFS 对齐
- 实况：移除机场 METAR 修正链路与 HCAI 下载路径（下载过慢），校准帧
  改为 HSD 分段独占；satpy/pyresample/aiohttp 等实况依赖此前未声明，
  新增 `nowcast` extra
- 实况发布门：覆盖率按文档契约逐采样点计算；语义改为**有可用采样即
  发布**，覆盖率随结果披露（`calibrated_sample_coverage_ratio`），
  仅零覆盖 fail-closed
- 旧原生 dylib 残留已废弃符号：重建后 EC 路径回归稳定
- 根路径 `/` 自动跳转预测工作台；文档（PRINCIPLES/README 中英）
  GitHub 数学渲染全面修复（转义、列表结构、lt/gt）

**改进**

- CAMS/ADS 批量预取：事件窗口多个时刻合并为一次 ADS 请求，冷启动
  CAMS 阶段时延约减半
- GFS/EC 单点报告字段集对齐（70 vs 70，69 共有；仅剩源特有字段）
- 精简代码库：移除未接入服务路径的模块与前端组件，收敛公开 payload
  字段到实际产出范围
- 新增 GitHub Actions CI（pytest / cargo test / svelte-check / docker
  build / macOS+Windows 桌面打包）；DEPLOY 补实况预热 cron 示例与
  token 步骤
- **PySide6 桌面应用**（`desktop/app.py`）：本地单机形态，与 Web 服务
  共用同一预测核心路径（数值一致）；观测点表单/常用城市/进度日志/
  峰值档位卡片/逐五分钟质量曲线与台账；CI 自动出 macOS dmg 与
  Windows exe 目录

## v0.1.0 (2026-11-07)

首个公开发布版本。First public release.

**引擎（Python + Rust）**

- 完整预测链路：GFS 0.25° 子集下载（fail-closed 位图掩膜 + mmap 解码缓存）、
  三族云柱派生、ECMWF IFS 第二模式源、CAMS 11 层 532nm 气溶胶剖面（含
  lead 回退）
- Rust 光追评分器（CPU）：逐观测点 × 逐五分钟步长的太阳入射 + 观测者返程
  双向追踪，含地球曲率、地形/海面下界、半拉格朗日风场平流（RK2 中点风）、
  36 方位 × 90 仰角视角球带积分、目标甲板自遮蔽距离衰减与连接迟滞、时间
  括号占空比混合
- 全国区域批处理（共享张量批量，90 个 Rust 契约测试）与单点精算
- 云属诊断：压力族兼容判定 + 证据驱动云属代理 v2（相态 + 教程经验厚度
  阈值，显示专用、不参与评分），前端附烧霞适配度排序
- 实况 nowcast：向日葵 9 HSD + HCAI 校准卫星云柱（多观测 + 落地判定）

**服务**

- FastAPI 单进程同时提供 API（`/api/v1/firesky/*`）与前端 SPA 静态托管
- 异步预测 job（SSE 进度 / 取消 / 相同请求去重）、全国摘要 / 截面 / 诊断
  端点、数据资产状态与 prune
- CAMS/ADS 下载有界并发（默认 2，`FIRESKY_CAMS_DOWNLOAD_WORKERS` 可调 1–4），
  缓解冷缓存首跑的 ADS 排队等待

**前端（SvelteKit + Tailwind 4）**

- 预测 / 实况 / 形势图三页 + 管理控制台（总览 / 实时计算 / 运行队列 / 数据资产）
- 全站液态玻璃材质体系（明暗双主题、亮色 Warm Sand 色板统一）、地图图层
  控制、云属卡片

**部署**

- Docker Compose 三阶段构建（Rust → Node → python:3.13-slim，非 root 运行）
- 裸机部署文档覆盖 Linux systemd / macOS launchd / Windows（PowerShell、
  任务计划、NSSM、WSL2）三平台，含反代 / cron 定时 / 安全清单 / 排障
- GPL-3.0-only 许可证；致谢 SunsetBot 火烧云教程
  （<https://www.sunsetbot.top/halo/>）
