# P3-12 关窗、后台恢复和退出保存

2026-11-30，在 `GPUI@185fcaa2` 工作树实现。按 Tauri 的用户操作区分关闭窗口和退出应用。P3-12 保持进行中。

| 操作 | GPUI 行为 | 主要代码（相对 `crates/`） |
| --- | --- | --- |
| 关闭主窗口 | 按 `close_behavior` 询问、转入后台或退出。确认层接管键盘，取消后归还焦点。 | `tterm-gpui/src/terminal_demo/window/background/`、`window/strip.rs` |
| 记住选择 | 保存 `close_behavior` 字段，保留其他配置；写入失败保留窗口和待处理的选择。 | `tterm-core/src/config/close_behavior_file.rs`、`tterm-gpui/src/config_state/close_behavior.rs` |
| 后台与恢复 | macOS、Windows 在图标可用时隐藏窗口，从图标恢复原窗口和焦点。图标不可用时最小化，Linux 采用最小化。 | `tterm-gpui/src/terminal_demo/native_tray.rs`、`window/native_bridge.rs` |
| 退出应用 | 共享策略检查运行中的隧道和未上传的 SFTP 文件。用户确认后先保存工作区，再保存窗口位置，最后移除窗口。保存失败可重试或继续使用，再退出时重新核对阻塞项。 | `tterm-core/src/background/`、`tterm-gpui/src/terminal_demo/runtime/exit.rs`、`window/session_workspace.rs` |

## 自动化与平台范围

在 macOS 27.2 arm64 上，从仓库根目录执行 AGENTS.md 的 pnpm、Rust 检查。生产窗口由 GPUI Root 包装，回归同时覆盖包装根保存成功和首次保存失败后重试。Windows 交叉编译在 `ring` 的 C 构建处缺少 Windows SDK `assert.h`。Windows、Linux 构建和各平台实际系统托盘、菜单级退出与真实 SSH 后台连接保活留待平台验证。P3-12 任务卡另外列出的普通活动会话、进行中传输和日志刷盘条件仍待逐项核对。

中间测试曾有目录启动 PTY 超时，单独及多轮默认并发运行均有通过，根因未证实。两个工作区测试进程共用临时目录时也发生过远程编辑器 50 MiB 夹具被提前删除。全量复验使用独立 `TMPDIR`，保持 libtest 默认并发。

## 本机复验结果

工作区根目录执行 `pnpm lint && pnpm format:check && pnpm check:tokens && pnpm typecheck && pnpm test && pnpm check:size`。六项通过，Vitest 188 个文件、1368 项通过。`cargo fmt --all --check`、`cargo clippy --workspace --all-targets -- -D warnings` 和 `git diff --check` 通过。使用空的独立临时目录执行 `TMPDIR=/tmp/p312-final-scratch cargo test --workspace`，累计 3639 项通过、0 失败、78 项忽略。全过程未调整测试时限与性能负载。

`node scripts/perf/gpui-release-frame-budget.mjs`，darwin arm64，10 CPU，rustc 1.99.1，工作树基点 `185fcaa2`。两项独立 release 测量的输出摘录如下。

```text
30-background p50=117.167µs p95=563.084µs; baseline_frames=120 loaded_frames=120
warmup_advanced=30; frame_window_advanced=30
sessions=30 bytes=31457280 applied=31457280 acknowledged=31457280 parsed=31457280 wall_us=191686 rate_mib_s=156.51 deadline_us=500000 completed=true
release gate: passed, 2 measurements (frame, throughput)
```
