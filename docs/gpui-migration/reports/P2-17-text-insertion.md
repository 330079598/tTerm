# P2-17：向指定终端插入纯文本

## 后续子项：向指定会话提交命令

2026-11-29，基于 `GPUI@324801b4`。`Session::submit_command` 与插入纯文本的区别在于显式追加 Enter。它按目标会话的实时括号粘贴模式使用现有 `composer_input` 编码一次，经该会话的 PTY 写入路径送出，不再走剪贴板或二次粘贴编码。旧会话或 SSH 确认提示持有输入时，由已有 `write_input` 检查返回错误。

新增 `submit_command_targets_one_generation_and_encodes_once`：两个独立回环接收端比对完整字节。验证尾部换行收敛为一个 CR、多行在模式打开时只包一次、关闭后不包装，以及显式向后台会话提交不串到前台。定向 1/1 通过，前端六项和严格 Clippy 通过，全量 Rust 3562 通过、4 失败、41 忽略（仍仅 Windows `hook_input`）。不含逐行等待提示符、广播或 P4 界面，不签收 P2-17 整卡。

## 此前子项：纯文本插入

2026-11-29，Windows x64，`GPUI@8ff68954` 加未提交工作树。只交付文本插入入口，不签收 P2-17 整卡或 G2。

`terminal-view/src/view/clipboard.rs` 将现有确认入口公开为 `TerminalView::insert_text`。`ime.rs`、`pointer.rs` 里的粘贴手势以及剪贴板和文件拖入仍走同一路径。调用方给出未编码的文本，不需要改系统剪贴板；批准后按接收终端当前的模式过滤、归一化并写入，不自动追加 Enter。已编码的编写器命令不能再次走这条路径，否则会二次包装；本批未接广播、命令提交、逐行节奏或 P4 界面。

| 核对 | 本次结果 |
| --- | --- |
| `cargo test --workspace --lib insert_text_` | 2 项通过。指定视图只收到输入的 UTF-8，另一个视图不收到字节；多行插入等待确认后按最新模式只加一对括号，内部换行变为 CR，尾部无额外回车。见 `src/view/input_tests.rs`。 |
| 前端六项；Rust 格式、严格 Clippy；`git diff --check` | 通过。 |
| `cargo test --workspace --no-fail-fast` | 3514 通过、4 失败、41 忽略。仅 `agent_integration::hook_input` 四项失败，未跳过。 |
| Windows 独立 release 性能门禁 | 加载 p95 0.3003 ms，预热及采样窗口 30/30 会话推进。独立吞吐 30 MiB 全部应用、确认：136.528 ms（219.74 MiB/s）。不等同于固定 macOS 任务或桌面验收。 |

本卡三次 `pi` 派发均未完整通过审查。第三稿检查的是单独创建的空缓冲区，并将换行错误地期望为 CRLF；协调者接管，改为对真实会话输入接收器断言后复验。
