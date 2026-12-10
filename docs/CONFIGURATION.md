# 配置参考（CONFIGURATION）

> firesky 的全部配置面：YAML 文件、环境变量、优先级规则。
> 中文为主，English version: [CONFIGURATION.en.md](CONFIGURATION.en.md)

## 1. 配置文件与优先级

| 层 | 位置 | 说明 |
|---|---|---|
| 显式参数 | `load_settings(path)` / python 调用 | 最高 |
| 环境变量 | `FIRESKY_CONFIG=/path/to/your.yaml` | 次之 |
| 内置默认 | `src/firesky/config/web_server.yaml` | 兜底（缺文件也能起，全走默认值） |

容器镜像内置 `docker/web_server.yaml`（缓存目录指向持久卷 `/data`），
由 `FIRESKY_CONFIG=/app/etc/web_server.yaml` 激活。

验证当前生效配置：`make contract`（看 algorithm/cache_version）+
日志启动段。

## 2. `web_server.yaml` 全字段

```yaml
server:
  host: 127.0.0.1            # 监听地址；公网部署请保持 127.0.0.1 并走反代
  port: 8765                 # API + SPA 同端口
  workers: null              # 预测并行进程数；null=自动；预测是 CPU 密集，建议 ≤ 物理核数
  aerosol_source: cams       # auto | cams | fallback
                             #   cams=只用 CAMS 缓存（缺则报错）
                             #   fallback=缺 CAMS 时用 Open-Meteo 空气质量 AOD（精度降级，会在响应里标注）
  report_dir: reports/web    # 已缓存的 JSON 预测报告目录
  gfs_cache_dir: .cache/firesky/gfs                # GRIB2 + mmap 解码缓存
  ecmwf_cache_dir: .cache/firesky/ecmwf            # EC 开放数据缓存
  map_cache_dir: .cache/firesky/map-frames         # v25 地图帧
  regional_cache_dir: .cache/firesky/regional-forecasts   # v125 区域结果 + 摘要
  point_cache_dir: .cache/firesky/point-forecasts  # v121 点预测缓存
  satellite_cache_dir: .cache/firesky/himawari-hsd        # HSD 紧凑缓存（大，配 prune）
  satellite_warmup_token: null  # 卫星预热端点的本地管理令牌；公网部署必须设置
  forecast_cache_seconds: 300   # 预测响应内存缓存 TTL
  regional_refresh_payload: null  # 固化的区域刷新参数（可选 dict），cron 体可留空

logging:
  level: INFO           # DEBUG | INFO | WARNING | ERROR
  dir: logs             # 按天切割
  app_name: firesky
  when: midnight        # 轮转周期
  backup_count: 14      # 保留天数
```

## 3. 环境变量（`FIRESKY_*`）

### 3.1 核心运行时

| 变量 | 默认 | 说明 |
|---|---|---|
| `FIRESKY_CONFIG` | 内置 yaml | 配置文件路径（见 §1） |
| `FIRESKY_NATIVE_LIBRARY_PATH` | 自动搜索 | 直接指定 dylib 路径（Docker 镜像内必设） |
| `FIRESKY_NATIVE_VARIANT` | auto | `cpu` / `gpu` / `cpu-pgo` —— 变体 dylib 选择 |
| `FIRESKY_COMPUTE_BACKEND` | auto | `auto` / `cpu` / `gpu` —— 请求级后端也可在 payload 覆盖 |
| `FIRESKY_REDIS_ADDR` / `_PASSWORD` / `_DB` / `_TTL_SECONDS` | 空（禁用） | 可选 Redis：仅缓存 `/data/latest/refresh` 的周期探测；所有失败优雅降级 |

### 3.2 下载与并发

| 变量 | 默认 | 说明 |
|---|---|---|
| `FIRESKY_GFS_DOWNLOAD_WORKERS` | 4 | NOMADS 并发下载 |
| `FIRESKY_GFS_DOWNLOAD_ATTEMPTS` | 4 | 单文件重试次数 |
| `FIRESKY_GFS_DECODE_WORKERS` | 2 | GRIB2 解码线程 |
| `FIRESKY_ECMWF_DOWNLOAD_WORKERS` | 4 | EC 下载并发 |
| `FIRESKY_CAMS_DOWNLOAD_WORKERS` | 2 | CAMS/ADS 下载并发槽（1–4，批量预取已合并为单请求，此槽仅约束并发兜底下载） |
| `FIRESKY_REGIONAL_DERIVE_WORKERS` | 自动 | 区域云柱派生进程数 |
| `FIRESKY_NATIONAL_BATCH_MIN_POINTS` | 64 | 区域批切共享批量的最小点数 |
| `FIRESKY_DIAGNOSTIC_COMPRESSION_LEVEL` | 3 | 诊断包 zlib 压缩级（0–9） |

### 3.3 原生评分器开关（性能/调试，日常不动）

探空与霞光探针（Rust 引擎）：

| 变量 | 默认 | 说明 |
|---|---|---|
| `FIRESKY_INCLUDE_SOUNDING_LEVELS` | 桌面单点开启，纯区域排行关闭 | `1/true/on` 开启、`0/false/off` 关闭。GFS 追加 100/150/900/950/975/1000 hPa 与 2 m 温湿、10 m 风；EC 追加 100/150/1000 hPa 与可用的 10 m 风。请求级显式开关优先。 |
| `FIRESKY_NATIVE_SOLAR_CLOUD_MODEL` | `legacy` | `legacy` 保持原主评分；`er_markov` 启用温度相关消光的两态 Markov 太阳路径，1 km 子步长。此模式尚未重校准质量阈值，应在重新计算的结果上比较。 |

旁路数组不扩展 GFS 11 层、EC 9 层或 24 列评分剖面。旧缓存缺少探空数组时仍可读取，输出完整度限制；允许下载时旧 EC/GFS 原始缓存会尝试升级，离线或非取消失败时回退现有缓存。派生帧缓存（`derived_cache`）会一并持久化探空旁路数组；旧派生缓存缺少这些数组时，在需要探空的单点请求下会自动升级重建一次。已保存报告不会自动更新。

`compute_fire_cloud_probe` / `POST /api/v1/firesky/forecasts/probe` 的 `mode` 默认 `hybrid`，可选 `sunsetbot_compat`；此参数只控制诊断探针，与区域主评分环境变量独立。探针/Skew-T 图表 UI 暂未接入各端；macOS 设置页已提供 `FIRESKY_NATIVE_SOLAR_CLOUD_MODEL` 的 `legacy` / `er_markov` 切换选项（默认 `legacy`）。

以下全部是**可选**微调，默认值即生产值；完整清单以
`grep -rhoE 'FIRESKY_[A-Z0-9_]+' engine/src | sort -u` 为准。

| 组 | 代表变量 | 作用 |
|---|---|---|
| 分级内存上限 | `FIRESKY_NATIVE_MEMORY_LIMIT`（支持 `M`/`G` 或 `auto`/`system`；不设时按宿主机物理内存分档，> 12 GiB 封顶 `6 GiB`；最低 `512 MiB`）、`FIRESKY_NATIVE_DIAG_MEMORY_POLICY` | 按 `Minimal / Low / Balanced / High / Ultra` 五档统一控制共享缓存预算（见下表）；`auto` 按宿主机 RAM 的 45% 缩放并钳位在 `2–24 GiB` |
| 时间缓存模式 | `FIRESKY_NATIVE_EXACT_TEMPORAL_KEYS`（精确位级键）、`FIRESKY_NATIVE_LEGACY_QUANTIZED_TEMPORAL_KEYS`（旧版 `Quantized120` 量化）；均不设时默认 `Consistent120` | 共享 motion/各层缓存的时间键量化策略。`Consistent120` 为自洽 120 s 桶（`left+right == span`）；`Exact` 键数超预算时共享稠密表按频率截断或退回无共享 |
| 共享路径缓存 | `FIRESKY_NATIVE_SHARED_SOLAR_PATH_SAMPLE_MIN_OBSERVERS`（默认 2048）、`FIRESKY_NATIVE_SHARED_SOLAR_PATH_*_MAX_BYTES`（按档位默认，不再独立 8 GiB）、`FIRESKY_NATIVE_DISABLE_SHARED_SOLAR_PATH_SAMPLE_CACHE` | 观测点 ≥ 阈值时共享太阳路径模板；`*_MAX_BYTES` 均支持裸字节或 `M`/`G` 后缀，内存紧张时用 `DISABLE_*` 逐个关闭 |
| 共享几何缓存 | `FIRESKY_NATIVE_SHARED_MOTION_MAX_BYTES` / `DISABLE_SHARED_MOTION_CACHE` / `DISABLE_SHARED_TERRAIN_CACHE` / `DISABLE_SHARED_WIND_CACHE` / `DISABLE_SHARED_AEROSOL_COLUMN_CACHE` | 平流云场/风/地形/气溶胶列的跨观测点共享；motion 默认上限随档位取 `512 MiB – 4 GiB` |
| 多方位路径 | `DISABLE_MULTI_BEARING_PATH_CACHE` / `ENABLE_MULTI_BEARING_PATH_AEROSOL_SAMPLE_CACHE` / `MULTI_BEARING_PATH_MIN_OBSERVERS` / `FIRESKY_NATIVE_SHARED_SOLAR_PATH_MULTI_*_MAX_BYTES` | 观测者返程多方位扩展 |
| 实验太阳光缓存 | `FIRESKY_NATIVE_EXPERIMENTAL_SOLAR_LIGHT_CACHE`（默认关闭，`off|auto|consistent120|q<deg>`）、`FIRESKY_NATIVE_SOLAR_LIGHT_CACHE_MAX_BYTES`（支持 `M`/`G` 或 `0` 禁用） | 显式开启的可选近似加速：复用太阳照度腿（有损，小批 `< 2048` 观测点默认封顶 `256 MiB`）；计入 `hashbrown` 桶表 1.6× RSS 原子预算 |
| 紧凑输出账本 | `FIRESKY_NATIVE_KEEP_VETO_LEDGER`（默认仅在非紧凑输出保留） | 默认 `compact_results=true` 时跳过未导出的 veto 账本光追以保无损提速；设置此变量可恢复计算 `out[77..82]` |
| GPU（可选 feature） | `FIRESKY_GPU_REDUCTION_MIN_TARGETS`（2048）、`GPU_MIN_FEATURES`、`DISABLE_NATIONAL_GPU_*`、`NATIONAL_GPU_*_MAX_BYTES`、`ENABLE_NATIONAL_PROFILE_GPU` | 仅 `--features gpu` 编译时有意义；CPU 最小集可忽略 |
| NEON | `FIRESKY_NATIVE_DISABLE_NEON_BLOCKING`（默认开 NEON） | aarch64 阻挡与相交向量化开关 |
| 诊断 | `FIRESKY_NATIVE_DIAG_MEMORY_POLICY` / `FIRESKY_NATIVE_DIAG_SHARED_MOTION_KEYS` / `FIRESKY_NATIVE_DIAG_SOLAR_RAY_BUNDLES` / `CANONICAL_PATH_DIAG` 等 | 排查/校验用 |

**统一分级内存策略（`NativeCacheMemoryPolicy`）**

- 默认总上限（未设 `FIRESKY_NATIVE_MEMORY_LIMIT` 时）：`<= 6 GiB RAM → 2.5 GiB`、`<= 8 GiB → 3.5 GiB`、`<= 12 GiB → 4.5 GiB`、`> 12 GiB → 6.0 GiB`（探测失败按 `6.0 GiB`）。
- 档位分档与各共享缓存默认上限：

| 档位 | `limit_bytes` 区间 | `motion_cache` | `path_single` | `path_multi` | `path_sample` | `path_multi_sample` | `solar_light` | `experimental=auto` 太阳光模式 |
|---|---|---:|---:|---:|---:|---:|---:|---|
| `Minimal` | `<= 3 GiB` | 512 MiB | 256 MiB | 256 MiB | 256 MiB | 256 MiB | 0 | 关闭 |
| `Low` | `3 < limit <= 4.5 GiB` | 1,536 MiB | 512 MiB | 512 MiB | 512 MiB | 512 MiB | 0 | 关闭 |
| `Balanced`（桌面默认） | `4.5 < limit <= 7 GiB` | 3,072 MiB | 1,536 MiB | 1,024 MiB | 2,048 MiB | 1,024 MiB | 512 MiB | `consistent120` |
| `High` | `7 < limit <= 10 GiB` | 3,072 MiB | 2,048 MiB | 1,536 MiB | 4,096 MiB | 1,536 MiB | 2,048 MiB | `q0.100` |
| `Ultra` | `> 10 GiB` | 4,096 MiB | 2,048 MiB | 1,536 MiB | 8,192 MiB | 2,048 MiB | 4,096 MiB | `q0.050` |

> 注：`*_MAX_BYTES` 未显式覆盖时直接继承当前档位上限（不再独立放行 8 GiB 太阳路径样本表）；默认 `6.0 GiB` `Balanced` 档实测全国 GFS（36,685 点 + 694 城）峰值 RSS 为 `5.12 GiB`（开启 `q0.10` 实验缓存时为 `5.22 GiB`）。验收仍需测量含 worker 缓存与输出在内的真实进程峰值 RSS / physical footprint。

## 4. `pyproject.toml` 依赖组

```bash
pip install -e .              # 引擎 + 后端必需
pip install -e ".[dev]"       # + pytest
pip install -e ".[cams]"      # + cdsapi（CAMS 下载，需 ADS key）
```

## 5. 前端配置（`apps/shared-web/`）

> 2026-11-13 更新：共享 Web SPA 已迁至 `apps/shared-web/`，`make frontend`、
> Docker 与引擎默认静态根统一构建该 package。`frontend/`（旧 SvelteKit 工程）
> 仍在仓库中待合并，不再是默认前端。

- API 地址：开发模式走 vite 代理（`/api/v1/firesky` → `127.0.0.1:8765`）；生产同源托管，
  无需配置；
- 构建产物 `apps/shared-web/dist` 由后端 SPA fallback 直接服务
  （可用 `FIRESKY_WEB_ROOT` 覆盖）。
