# 霞光探针与探空旁路实现验收

日期：2026-12-08。基于 `main` 的工作区改动，未提交、未发布、未安装应用。

## 实现范围

- GFS 增补 100/150/900/950/975/1000 hPa，EC 增补 100/150/1000 hPa，另保留地面气压、2 m 温湿、10 m 风。默认单点开启、纯区域排行关闭；可通过 `FIRESKY_INCLUDE_SOUNDING_LEVELS` 覆盖。
- 数组为独立可选 `sounding_surface`、`sounding_extra`、`sounding_extra_levels_hpa`。固定 GFS 11 层、EC 9 层、24 列评分 profile 和 `derivation::DEPTH` 未改变。旧缓存无旁路仍可读取。
- 原点最多四邻格和双时次插值，按气压合并，核心层优先；剔除地下等压面与低于原点地形的层，数据齐全时加入地面锚点。缺层与缺风不填造值。
- `engine/src/probe/` 包含两态重叠、301 点太阳光谱、热力与风诊断、冰晶习性、云带、调色盘、光线追踪和 JSON 合同模块。
- RPC `compute_fire_cloud_probe`、HTTP `POST /api/v1/firesky/forecasts/probe` 以及桌面单点报告自动附加链路已接入。接口参数见 `FORECAST_API.md` 第 7.4 节。
- 剖面支持 `bearing_deg`，新增并排 Markov 路径矩阵与有效地球半径诊断。自定义方位是指定垂直剖面内的诊断，不能据此声称重建了剖面外的三维太阳云路径。
- `spectral_color` 增补路径颜色及光学厚度；路径变暗不覆盖正质量评分的标签。模型开关纳入结果缓存身份。
- GFS/EC 独立解码及派生导出 RPC 也保留旁路数组。

## 两种探针口径

| 项目 | `hybrid`，默认 | `sunsetbot_compat` |
| --- | --- | --- |
| 云消光 | 有效水冰优先物理消光，否则温度经验表 | 温度经验表，局地仰角不高于 5 度 |
| 臭氧 | 17 点吸收表、完整高空球面路径 | 固定经验 Chappuis 曲线 |
| 散射与调色 | 逐波长增强、log-Reinhard、IEC sRGB | 全谱最大增强、蓝天校色、sqrt 曝光与 2.2 gamma |
| 气溶胶标高 | 手动、探空干稳定度、1.4 km 依次回退 | 手动、探空干稳定度、2.0 km 依次回退 |

只有 `selected_ray` 带两条完整 301 点光谱。50 条扇面与 5 条参考线仅带摘要；调色盘只带 10x20 hex。扇面时序使用同一剖面，不代表模型云场随时间演变。

1000 km、12 层探空测试夹具的序列化体积：交互 hybrid 116810 bytes，compat 82114 bytes；自动 hybrid 85736 bytes。均低于 120000 bytes 测试门限，但原计划 25-40 KB 的估计未达到。这是固定夹具的测量，不能保证任意允许输入的输出都小于此门限。

## Legacy 与 Markov 实测

主评分仍默认 `legacy`，只有 `FIRESKY_NATIVE_SOLAR_CLOUD_MODEL=er_markov` 显式启用实验口径。

以下为固定均匀合成云带测试，不是实际天气、准确率或观测验证；近零值按 8 位小数显示。

| 云况 | 高度 m | 云量 | 路程 km | Legacy | Markov | 相对变化 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 晴空 | 5000 | 0 | 100 | 1.00000000 | 1.00000000 | 0.00% |
| 薄卷云 | 10000 | 0.3 | 100 | 0.68116796 | 0.41040915 | -39.75% |
| 厚卷云 | 10000 | 0.8 | 100 | 0.24994358 | 0.08550026 | -65.79% |
| 中层碎云 | 5000 | 0.3 | 100 | 0.68116796 | 0.22902736 | -66.38% |
| 中层全覆盖 | 5000 | 1.0 | 100 | 0.13707165 | 0.00000000 | -100.00% |
| 低层碎云 | 1000 | 0.3 | 100 | 0.68116796 | 0.07964041 | -88.31% |
| 单格低层全覆盖 | 1000 | 1.0 | 20 | 0.24272579 | 0.00000000 | -100.00% |
| 低层多云 | 1000 | 0.7 | 100 | 0.31902045 | 0.00246231 | -99.23% |

`national` 在实验开关下为 194 通过、4 失败，原断言未修改：

- `incoming_cloud_integral_does_not_skip_repeated_cells_or_overweight_the_last_step`：细/粗步长光学厚度为 5.0898395 / 5.0957565，超出旧模型相等容差。
- `identical_stationary_frames_preserve_real_cloud_gaps_at_every_interpolation_weight`：family=2、weight=0 的 out[44]=0.0012684432，未满足旧阈值。
- `saturated_all_sky_area_does_not_apply_a_second_incoming_cloud_penalty`：未满足 `out[VIEW_DIAGNOSTIC_OFFSET+1] > 0.5`。
- `solar_ledger_keeps_geometry_for_an_opaque_cloud_path`：实验模型的 opaque cutoff 使 `path_cloud_transmission_before_target_self` 为零，未满足旧模型正值断言。

实验模型批量/单层路径一致性测试通过。以上失败说明新口径不能直接替换现行评分阈值；没有据此改默认值或调低旧断言要求。

## 有效地球半径

探针使用 `R_eff(h)=6371+1270*exp(-max(h,0)/14)` km，h 单位 km。固定 `7/6 R_E` 为 7432.8333 km。

| 高度 km | R_eff km | 相对固定半径差 km | 相对变化 |
| ---: | ---: | ---: | ---: |
| 0.2 | 7622.9861 | +190.1528 | +2.5583% |
| 2 | 7471.9349 | +39.1016 | +0.5261% |
| 10 | 6992.7179 | -440.1154 | -5.9212% |
| 14 | 6838.2069 | -594.6264 | -8.0000% |

探针输入几何太阳高度角，避免双重折射；`national` 仍用原 6371 km 几何和原折射，不再叠加此 R_eff。

## 验证结果

- `cargo test --manifest-path engine/Cargo.toml`：最终 986 个库测试、23 个集成测试通过，共 1009 通过、7 忽略；忽略项需要外部实际数据或大文件下载。
- 中途未修改的 GEOS-FP 本地 HTTP 模拟测试曾出现一次连接提前关闭，单独重跑及最终全量重跑通过；不将此解释为已完成线上 GEOS-FP 验收。
- `cargo test --manifest-path engine/Cargo.toml --lib solar_cloud_transmission_legacy_vs_er_markov -- --nocapture`：通过，数值见上表。
- `FIRESKY_NATIVE_SOLAR_CLOUD_MODEL=er_markov cargo test --manifest-path engine/Cargo.toml --lib national`：194 通过、4 失败，见上节。
- `cargo check --manifest-path engine-mobile/Cargo.toml`：macOS ARM64 宿主检查通过。
- Clippy：完成 lib/tests 检查，无编译错误；对新增文件和 diff 新增行核对，无告警命中。仓库其他代码仍有现存告警，未进行无关清理。
- 本机工具链注意：裸 `cargo clippy` 命中 Homebrew 1.100.1，而全局 Cargo rustc 钉扎 rustup 1.99.1，最初 E0514；通过 PATH 和明确 rustup cargo-clippy 路径统一后检查通过，未清理既有构建产物或改全局配置。
- 最新二进制实际运行：两种模式 CLI RPC 均成功；本地 HTTP 成功请求 200、无效请求 400；验证 301 点光谱、50 条扇面及调色盘维度。
- 本机 ecCodes 2.50.1 编码 GRIB2：GFS 102 条、EC 76 条消息，四格网格，真实解码及派生导出通过；旁路形状分别为 `[4,6,5]` / `[4,3,5]`，地面 `[4,5]`，并核对实际数值。删去额外压力层的对照输入，其 `columns.npy`、`profiles.npy` 与增补输入逐字节相同。
- 自定义方位经真实存储 bundle 的 execute 路径验证，方向改变会改变所取温度；默认方位和太阳方位一致。旁路形状、摘要完整性、旧缓存、高原地下层、缺测插值、地形截断与正质量标签有回归覆盖。
- compat 使用锁定上游 TypeScript 实算结果核对选定光谱、调色盘、湿球与气块指标；这是固定夹具数值回归，不是所有输入逐一等价的证明。

本轮临时验证脚本位于 `/tmp/firesky-probe-runtime.cjs`、`/tmp/firesky-probe-grib.cjs`；未进入仓库。

## 许可证与验收边界

锁定 `windy-plugin-fire-cloud-probe` v0.4.57 / `9da250204b17d8952cd28b954e1e86e8f7ed706c`。八个新模块均保留 MIT 三行归属，完整许可位于 `third_party/windy-plugin-fire-cloud-probe-LICENSE`。未复制或依赖 `@sedimentary-cloud/cloud-genus`；基础云属为 FireSky 自有高度/气压启发式并明确标注，冰晶习性为文献近似候选而非概率。

| 平台/边界 | 编译 | 实际运行 | 真机/界面验收 |
| --- | --- | --- | --- |
| macOS ARM64 引擎 | build/test/Clippy 通过 | CLI RPC、本地 HTTP、编码 GRIB2 通过 | 未重新打包或安装原生 App，未验收 App 界面 |
| engine-mobile | macOS 宿主 cargo check 通过 | 未运行移动 FFI | 未验收 |
| iOS / Android | 未进行目标交叉编译 | 未运行 | 未真机验收 |
| Windows / Linux | 未编译 | 未运行 | 未验收 |
| 各平台 UI | 无改动 | 未测 | 未测 |

线上 NOMADS / EC 真实下载未验收。未发布或安装新版本；旧的已保存报告和任务快照不会自动更新，需要新构建与重新预测。
