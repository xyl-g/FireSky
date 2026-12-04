# EC 来源披露与构建清理闭环（2026-12-03）

## 行为

- `data_provenance` 增量公开 `cloud_semantics`、`cloud_phase_semantics`、
  `unsupported_reasons`、`cloud_source_fields`、`surface_weather_gate`；
  原 `ecmwf_provenance` 合同与现有字段保留。
- 五端按实际溯源区分 HCC/MCC/LCC 分层云与旧 TCC-only 云柱代理，
  展示模型层凝结物缺失、相态未知与地面天气否决不可用等限制。
- 客户端逐字段优先采用非 null 的 `ecmwf_provenance`，缺失字段从
  `data_provenance` 补齐；旧报告没有证据时显示“未记录”，不推断分层能力。
  气溶胶优先显示报告来源，有明确 CAMS 使用记录时才补为 CAMS。
- Web 不再丢弃限制原因数组；Swift 新增限制说明允许完整换行。
- 两个 Rust 清单采用行号级调试信息；清理工具只删除持锁 debug 配置下的
  旧代次，保留代次内对象文件。使用方法见 [构建清理说明](BUILD_DEBUG_CLEANUP.zh-CN.md)。

## 本机验证

| 项目 | 结果与边界 |
| --- | --- |
| Rust EC 回归 | `cargo test --manifest-path engine/Cargo.toml --locked ecmwf --lib`，22 项通过 |
| 移动 Rust 适配层 | `cargo check --manifest-path engine-mobile/Cargo.toml --locked --target-dir engine/target` 通过；为 host 检查 |
| 清理夹具 | 8 项通过；含真实 Cargo 进程锁竞争、清理后复用、被淘汰配置重建与源码变化后重建 |
| Swift 来源夹具 | macOS、iOS 两份实现均通过分层云、旧缓存、缺字段、优先级、气溶胶来源检查 |
| macOS | Swift Package 编译通过；未将本次编译作为真实天气链路验收 |
| iOS | Xcode 模拟器 Debug 构建通过；未做真机验收 |
| Android | `:app:compileDebugKotlin` 通过；未做设备运行验收 |
| Web | 187 项测试通过，Svelte 检查无错误/警告，生产构建通过 |
| Web 浏览器夹具 | 实际组件在 1440/390 像素下检查三种溯源场景，内容正确且无横向溢出；另检查窄屏深色主题 |
| 脚本与差异 | macOS 构建脚本语法、修改的 Rust 文件格式及 `git diff --check` 通过 |

Web 截图保存在本机 `output/playwright/ec-*.png`，不纳入版本库。
这些固定报告与截图只证明展示行为，不证明预测精度或真实下载链路。

## 尚未验证

- Windows：本机没有 .NET/WinUI 编译环境，本轮仅完成源码与翻译核对。
- GitHub CI：已增加 macOS/Linux 清理夹具和 Swift 来源检查，补齐移动 Rust
  与路径触发覆盖；本轮未 push，未执行远程 CI，也未发布新版本。
- 全仓 `cargo fmt --check` 存在其他文件的既有格式差异；本次修改的 Rust 文件单独检查通过。

原目录已有改动与实际天气缓存、报告保持原样；清理测试没有对其执行删除。
