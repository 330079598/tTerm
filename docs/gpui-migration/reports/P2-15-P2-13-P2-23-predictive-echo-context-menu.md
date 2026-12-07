# P2-15 预测回显、P2-13 命令标记导航/输出与 P2-23 终端右键菜单全量对齐实施与验收记录

- 日期：2026-12-07
- 分支：`GPUI`
- 提交：`79ca9ee3`、`b8e9e520`、`9585418a`、`43243a34`、`23342125`
- 结论：**转为进行中**（macOS arm64 前端 6 项 `pnpm` 检查、`cargo fmt --all --check`、全工作区严格 `clippy`、文件大小、对应模块全部单元测试及独立 release 帧预算/吞吐门禁均通过；跨平台物理桌面实机、真实高延迟 SSH 联调及整页视觉对照待补，不据此签收整卡或 G2/G3）。

## 1. 核心能力与 UI 基础层（子任务 A1）

- `crates/tterm-core/src/core/session/console_reset.rs`、`crates/tterm-core/src/services/mod.rs`、`src-tauri/src/core/commands/mod.rs`：将 `reset_pty_console_service` 下沉至 `tterm-core` 并暴露 `AppServices::reset_pty_console`，Tauri 命令改为薄代理（8/8 IPC 签名检查通过；新增 2 项异步单测）。
- `crates/tterm-core/src/session_log/text_name.rs`：移植 `terminal_text_file_name`（与 `src/lib/terminalText.ts` 保持相同非法字符替换、空白回退 `"terminal"` 与本地时间戳格式，5 项单测通过）。
- `crates/tterm-core/src/i18n/keys/terminal_context.rs`：补齐 21 个 `terminalContext.*` 翻译键并纳入 `i18n/tests.rs` 双语完整性检查（`keys.rs` 保持 793 行，20 项 i18n 测试通过）。
- `crates/tterm-ui/`：提取 `clipboard-paste.svg` 与 `file-down.svg`（lucide-react 1.48.0），新增 8 个 `MenuIcon` 变体（`Copy`/`Paste`/`Star`/`Search`/`FileDown`/`Bot`/`Highlighter`/`Link`），106 项 `tterm-ui` 测试通过。

## 2. 终端模型能力（子任务 A2，`crates/tterm-terminal`）

- `src/grid_text.rs`：统一行/单元格文本提取与 `Flags::WRAPLINE`（Alacritty 在续行前一行标记）向 xterm `isWrapped`（在续行标记）的转换。
- `src/command_marks/overview.rs`、`src/terminal/marks.rs`：暴露 `note_command_enter`、`is_at_prompt`、`scroll_to_previous_prompt`、`scroll_to_next_prompt`、`has_last_command_output`、`last_command_output_text`、`select_last_command_output`（13 项命令导航与输出集成测试通过）。
- `src/terminal/actions.rs`：实现 `soft_reset`（退出备用屏 + 等价 DECSTR 序列 + 恢复重置前光标 + 关闭全部鼠标上报模式 + 滚到底部，保留正常屏内容与回滚历史）、`clear_history`（`ED 2` → `ED 3` → `truncate()` 释放内存、清选区与命令标记、推进代数）与 `buffer_text`（对齐 `terminalBufferText`，11 项测试通过）。
- `src/terminal/prediction.rs`：提供 `TerminalPredictionScreen` 适配 `PredictionScreen` 与 `PredictiveEchoState`（7 项测试通过）。`terminal.rs` 保持 799 行，全 crate 497 项测试全过。

## 3. 终端视图层（子任务 A3，`crates/tterm-terminal-view`）

- `src/view/predictive_echo.rs`、`predictive_echo_tests.rs`：在 prepaint 阶段完成保留历史行映射、不透明背景防透字遮挡、延迟下划线、预测光标绘制与单字符 shaping（paint 阶段零 shaping、零模型锁）；预测可见时隐藏真实光标并复用光标闪烁定时，滚出视口或 IME 组合态时自动让位（9 项新测试通过）。
- `src/view/highlight.rs`、`highlight_tests.rs`：为 `KeywordHighlightOverlay` 新增每视图暂停/恢复开关（暂停 O(1) 短路且保留编译规则与缓存）与 `has_keyword_highlight()`；`view/clipboard.rs` 与 `view/mod.rs` 补齐 `selection_text()` 与 `refresh_view()`（4 项新测试通过，`view/mod.rs` 782 行，全 crate 276 项测试通过）。

## 4. GPUI 运行时接入（子任务 B1 / B2，`crates/tterm-gpui`）

- **P2-15 预测回显运行时（`window/predictive_echo.rs` + `predictive_echo/tests.rs`）**：每 SSH 标签通过 `InputObserver` 观测输入、在去重后的共享 `generation::spawn_output_wake` 上对账输出（`window.rs` 从 799 降至 774 行），仅在 `busy()` 时运行 100 ms 过期定时器（空闲零唤醒）；接入 `ConnectionSettingsChanged` 原位热更新、`TabPrompt(true)` 立即清空预测与 `can_predict` 密码提示互斥（14 项测试通过）。
- **P2-13 & P2-23 终端动作、右键菜单与快捷键（`window/terminal_actions.rs`、`window/context_menu/{rows,targets}.rs`、`window/keyboard.rs`、`window/strip.rs`、`session/input.rs`）**：
  - 补齐 `clear_terminal_history`、`reset_terminal`（异步 `reset_pty_console` + 提示符处自动发送 `\x0c` 重绘，非提示符弹提示且对未启用 Shell 集成的 SSH 附带提示）、`copy_last_command_output`（选中并复制、空输出弹提示）、`scroll_to_{previous,next}_command`、`save_terminal_contents`（原生保存对话框 + 后台写盘）、`save_selected_command`（打开命令库新建草稿）、`find_in_command_library`（带选中文本打开搜索）、`toggle_tab_keyword_highlight`；
  - 终端右键菜单按 Tauri 顺序补齐全部非 ZMODEM 动作、图标、禁用态与平台格式化快捷键（打开时关闭活跃 SFTP 抽屉）；
  - `keyboard.rs` / `strip.rs` 接入 `TerminalClear`、`TerminalReset`、`TerminalSaveSelection`、`TerminalPreviousCommand`、`TerminalNextCommand`、`TerminalCopyLastCommandOutput`，`Session::input` 在包含 `\r` 时调用 `note_command_enter()`（29 项菜单测试 + 14 项终端动作测试通过）。
- **顺带修复的既有 macOS 构建/clippy 问题**：`crates/tterm-platform/src/native/{verification,badge}.rs` 两处 macOS clippy 错误，以及 `crates/tterm-gpui/src/terminal_demo/window/production.rs` 的 `on_reopen` 编译错误与 `let_unit_value` 告警。

## 5. 最终全工作区验证（macOS arm64）

- 前端 6 项 `pnpm` 检查：`lint`、`format:check`、`check:tokens`、`typecheck`、`test`（含 8/8 IPC 签名检查与 24 项门禁脚本测试）、`check:size`（2013 文件）全绿。
- Rust 静态检查：`cargo fmt --all --check` 与 `cargo clippy --workspace --all-targets -- -D warnings` 全绿。
- Rust 单元测试：`tTerm` 74、`tterm-core` 2156、`tterm-parity` 85、`tterm-terminal` 497、`tterm-terminal-view` 276、`tterm-ui` 106、`tterm-gpui` 1795+9 全部通过（仅暴露两处与本批无关的既有 macOS 测试问题：`tterm-platform` 的 `single_instance` 4 项因 macOS `TMPDIR` 超过 104 字节 `SUN_LEN` 失败，以及 `native_tray::tests::the_native_menu_builds_every_row_and_keeps_tunnel_checks` 在 macOS 非主线程调用 `muda::Menu` 失败）。
- Release 独立门禁（macOS arm64，10 CPUs）：前台 30 后台加载 p95 = **150.916 µs**（上限 16.667 ms；基线 p50 = 132.041 µs / p95 = 145.292 µs，加载 p50 = 134.666 µs / p95 = 150.916 µs，采样窗确认 3,476,800 B / 195.13 MiB/s），后台 30 会话 30 MiB = **154.818 ms / 193.78 MiB/s**（上限 500 ms，底线 60 MiB/s）。
- **待补**：真实高延迟 SSH 下的预测回显手感（`tc netem` 300 ms 对照）、bash/zsh/fish/PowerShell 实机命令跳转与输出复制、Windows 本地 ConPTY 软重置实测、跨平台桌面与整页视觉对照。
