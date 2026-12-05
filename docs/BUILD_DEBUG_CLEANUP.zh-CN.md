# Cargo debug 构建清理

两个 Rust 清单使用 `debug = "line-tables-only"`，保留行号与回溯信息。
需要变量级调试时，对相应清单运行：

```bash
CARGO_PROFILE_DEV_DEBUG=2 cargo test --manifest-path engine/Cargo.toml --locked
```

先预览旧构建代次，再按需执行：

```bash
FIRESKY_BUILD_RESIDUE_DRY=1 make prune-build
make prune-build
```

工具依赖 Python 3 标准库，适用于 macOS/Linux，不依赖 GNU/BSD `stat`。
默认在 `engine/target` 与 `engine-mobile/target` 的 debug 配置中，按 crate
保留最新两个代次，可用 `FIRESKY_BUILD_RESIDUE_KEEP=3` 调整（最少一个）。
支持直接 debug 目录与目标三元组下的 debug 目录，仅识别
`build/<crate>/<16位十六进制哈希>/out` 布局；其他布局会提示跳过。
保留代次中的 `.rcgu.o` 不单独删除。旧代次将直接删除，不进入废纸篓；
输出是按磁盘块估算的处理量，不保证等量增加空闲空间（硬链接/APFS 快照等会影响实际值）。

清理时持有相应 debug 配置的 Cargo `.cargo-lock` 排他锁；正在构建、
锁不存在或布局未知时跳过。拒绝根目录、用户主目录与符号链接根路径，
不跟随内部目录链接；不清理 release、天气缓存、报告或任务记录。
被清理的旧配置下次使用时由 Cargo 重建。

macOS 打包成功后会自动尝试清理；`FIRESKY_BUILD_CLEAN=0` 关闭自动清理，
`FIRESKY_BUILD_RESIDUE_DRY=1` 将自动清理也切换成预览。
清理失败会打印警告，不覆盖成功的打包结果。

验证命令（只在临时目录执行删除，并构建小型 Cargo 夹具）：

```bash
python3 -m unittest discover -s scripts -p 'test_prune_cargo_debug_residue.py'
```

测试覆盖真实 Cargo 锁竞争、清理后复用，以及源码变化后的重建；删除操作只在临时夹具目录执行。
