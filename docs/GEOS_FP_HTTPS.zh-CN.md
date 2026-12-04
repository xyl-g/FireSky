# GEOS-FP OPeNDAP 与 HTTPS 归档回退

## 使用

在设置中选择 GEOS-FP，正常执行数据准备。v2.5.1 优先使用 NASA HTTPS OPeNDAP 进行服务端区域裁剪，失败后自动回退 HTTPS 文件归档，不需要账号或 API Key；生产运行不需要 Python、NetCDF-C 或 HDF5-C。

v2.4.0 已将 HTTPS 引擎和当前原生界面一起构建。本机完整源码验证包：`dist/v2.4.0-local/FireSky.app`，已通过 FFI、Swift 夹具、冷启动、DMG 校验与安装布局检查。早期 `dist/geos-fp-https/FireSky.app` 是旧界面加新引擎的独立验证包，不作为 v2.4.0 发布产物。

```sh
open dist/v2.4.0-local/FireSky.app
```

OPeNDAP 的周期发现、数据下载与网络检测，对超时、连接失败、HTTP 408/429/5xx 等可重试错误最多尝试 3 次（含首次），第 2、3 次前分别等待 2 秒、5 秒，耗尽后才进入原有 HTTPS 文件归档回退。明确的 404 等不可用响应仍直接进入回退；取消或进度回调失败立即停止。各请求独立重试；进入归档回退时仍完整读取 AOD 和消光，避免混用两种来源。

默认 OPeNDAP 根地址：

```text
https://opendap.nccs.nasa.gov/dods/GEOS-5/fp/0.25_deg/fcast
```

HTTPS 归档备用地址：

```text
https://portal.nccs.nasa.gov/datashare/gmao/geos-fp/forecast
```

`FIRESKY_GEOS_FP_BASE_URL` 仍可覆盖数据源。HTTPS 归档根路径需要以 `/forecast` 结尾；显式指定归档可直接使用归档。自定义 OPeNDAP 地址不会回退到 NASA，以免混用独立服务。默认 NASA OPeNDAP 地址启用自动回退；回退始终保持原周期和有效时间，完整读取 AOD 与三维消光后才写入缓存，取消或进度回调失败不会发起备用下载。

## 读取与缓存

- 从每个 00Z/12Z 周期目录发现已发布时次，不假设尚未发布文件存在。
- 使用 HTTP Range 读取 HDF5 元数据和所需压缩块；检查 206、Content-Range 和强 ETag。服务器忽略 Range 或文件版本变化时拒绝继续。
- 按实际时间轴、经纬轴、压力层、单位和未缩放数据契约验证输入。
- 保留 AOD550、七种气溶胶消光之和、11 层压力轴及 180 度经线拼接。
- 输出原有带 SHA-256 校验的 `.fsopt`，继续使用现有缓存、文件锁和取消机制。
- 每个源文件读取最多传输 512 MiB，内存页缓存有界；不会把 1.7 GiB 文件直接整文件下载。
- 归档 Range 缓存保存在 GEOS-FP 数据根目录的 `.https-ranges-v1/`，不同区域与任务可以复用相同压缩块。每次打开仍向 NASA 确认强 ETag 和文件长度，缓存按 URL、ETag、长度隔离，每块额外验证 SHA-256，损坏块重新下载。缓存最多 1 GiB，优先淘汰最旧块；缓存不可写不影响正常下载。删除该目录可释放空间，代价是后续归档回退需要重新读取压缩块。

## 性能边界

以下带宽限制仅针对 HTTPS 文件归档回退。NASA 的 3D 文件按整层全球网格压缩，不能把单点或小区域直接转成同等大小的网络下载。区域裁剪发生在压缩块读取、解压之后。这是文件布局的限制。OPeNDAP 则由 NASA 服务端裁剪，只传输请求子集；持久化 Range 缓存减少重复读取，但不减少归档首次冷下载所需压缩块。

2026-12-01 本机恢复检查：OPeNDAP 目录已列出 2026-11-30 12Z 周期，三维时间轴连续覆盖至 2026-12-05 12Z。该周期 2×2 网格 AOD 子集返回 374 字节，七组分、17 个原始压力层子集返回 5121 字节，二进制解析完整、数值有限且非负。这是当次服务可用性样本，不代表所有区域、时刻或完整预报流程均已验收。

2026-11-30 本机实测：2026-11-29 12Z 周期、15Z 有效时刻，杭州附近区域，完整 AOD 和七种气溶胶 11 层廓线成功下载、合成、写入并解码 `.fsopt`。传输 275251202 字节，主下载约 310.62 秒；随后同文件缓存命中，无额外数据传输。该速度仅代表当次网络。

多时次首次准备可能需要数分钟并传输数百 MB 甚至更多，具体随时次数增加；两个下载工作线程并行。已有有效区域缓存会复用。网络检测仅读取 AOD 和两种消光的小样本，不触发完整 11 层下载。

## 验证

```sh
cargo test --manifest-path engine/Cargo.toml --lib geos_fp
cargo test --manifest-path engine/Cargo.toml --lib geos_fp::tests::live_https_archive_to_fsopt -- --ignored --nocapture
FIRESKY_GEOS_FP_BASE_URL=https://portal.nccs.nasa.gov/datashare/gmao/geos-fp/forecast cargo test --manifest-path engine/Cargo.toml --test geos_fp_https_live -- --ignored --nocapture
```

第二、三条命令会真实访问 NASA，并产生上述量级的网络流量。第三条还会经过生产解码入口、进行单点插值，保留 `output/geos-fp-https-live/` 中的真实缓存及 `acceptance.json`。常规测试包含目录缺口、错误范围、文件 ETag 变化、拒绝整文件响应、页缓存、取消、旧 OPeNDAP 兼容和 `.fsopt` 缓存复用。

补齐文件头连接重试后，生产 `network_probe` 的 GEOS-FP 项实测通过：12173072 字节、25.846 秒。该次 GFS 项通过，EC AWS 镜像项返回 HTTP 503；GEOS-FP 通过不代表其他上游数据源均正常。

最终独立应用包再次实测：GFS、EC AWS 镜像、GEOS-FP 三项均通过实际下载与解码；GEOS-FP 12173072 字节、22.599 秒。应用包通过严格签名校验、C/Swift FFI、Swift 夹具、应用冷启动及安装布局检查。此前 EC 503 未在这次复测中重现。

保留缓存的完整验收也已通过：275251202 字节、412.620 秒，经过生产 `cams::decode_path` 和空间插值，杭州测试点（30.25 N、120.25 E）AOD550 为 0.19119354，11 层消光值全部有限且非负，覆盖状态有效。数据是 2026-11-29 12Z 周期的 15Z 样本，不是当前时刻实况。真实 `.fsopt` 和详细结果保留在 `output/geos-fp-https-live/`。

真实下载与缓存验证不等于完整天气预报流程或其他平台的界面验收。Windows、Android、iOS 尚未针对这次修改完成运行验收。
