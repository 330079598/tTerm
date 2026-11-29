# P3-04 / P3-07：分屏组快捷键阶段记录

## 2026-11-29：组卡片整合复验

基线 `8125b6a2`，包含 P3-11 快速连接历史。下文较早记录中的「编号待对照」已有局部进展：分屏组现在显示一张卡。分屏 1、2 加独立标签 3 的回归检查实际卡片位置，覆盖拖动后的编号、最后聚焦窗格和键盘目标。隧道页返回测试检查点击代表窗格 2 的卡片后仍为同一对会话、相同分屏树和比例，焦点回到 2；不要求为窗格 1 再显示一张卡。

Windows 自动复验：前端六项、Rust 格式、严格 Clippy 通过；全量 `cargo test --workspace --no-fail-fast` 为 3561 通过、4 失败、41 忽略。仅四项既有 `agent_integration::hook_input` 失败，隧道页面、嵌套拖放和分屏快捷键无失败。单独运行 release 门禁：30/30 会话推进，加载 p95 0.3219 ms；30 MiB 在 135.129 ms 内全部确认。以上不是实体桌面拖动录屏、视觉比对或 G3 签收。

## 较早阶段记录

2026-11-29，Windows x64，`GPUI@8ff68954` 加未提交工作树。本记录不签收 G2、G3 或整个标签栏。

## 行为与复核

- Tauri 的 `useTabKeymap.ts` 按组编号，以该组最后聚焦的窗格作为目标。第一稿按窗格编号，虽通过当时的测试，但与参照不符，已退回。
- 改正后的例子：将 1、2 分屏并把焦点留在 2，再打开独立标签 3。快捷键 1 回到 2，快捷键 2 打开 3，编号 9 始终选最后一组。使用共享键位配置，不在 GPUI 中复制默认绑定。
- 协调者运行 `cargo test --workspace --lib switch_to_nth`：8 项通过，包括拖动后的顺序、焦点、无目标、改键与解绑。主要实现位于 `window/strip.rs`、`window/split_state.rs`；行为测试位于 `window/split_session_tests/shortcut_tests.rs`。
- 前后切换现在共用按组排序的目标列表。两窗格加一个独立标签时，前后切换应返回该组上次聚焦的窗格；只有一组时不得切到另一个窗格或重启会话。首次整组测试中跨组用例失败（期望可见 `[3]`，实际 `[1, 2]`）；使用隔离临时目录按默认并发重跑 `cargo test --workspace --lib split_session_tests` 得到 29/29。失败原因尚未证实，不把一次重跑当作稳定性证明。
- 后台终端 BEL 提醒点是独立改动。`cargo test --workspace --lib bell` 覆盖隐藏会话标记、可见会话不提示、切入后清除。普通后台输出不能因此通知窗口重绘。该测试没有验证物理桌面外观。

## 检查边界

- 加入 G3 改动前的 Windows 全量测试曾为 3498 通过、41 忽略；不是本批整合结果。
- 在响铃事件分发拆出 `window.rs` 后，前端六项、Rust 格式、严格 Clippy 和大小检查通过。该阶段 Windows 独立 release 测量为前台负载 p95 0.3318 ms、30/30 会话推进；30 MiB 全部确认用时 136.564 ms（219.68 MiB/s）。这次测量早于编号导航的分组修正，不能代替最终版本门禁或 macOS CI。
- 本批整合后的默认并发 `cargo test --workspace` 未通过。四个 `agent_integration::hook_input` 用例的子进程退出 `0xc0000142`，Git Bash 报创建 MSYS 命名对象失败（`NtCreateDirectoryObject`，`0xC0000022`）。在同一临时目录中独立 `sh -c 'echo ok'` 成功，不足以证明这些测试可运行。错误断言现附子进程状态和 stderr，原通过条件未放宽。

## 后续

编号和前后切换合在当前工作树后，Windows 再次单独执行 `node scripts/perf/gpui-release-frame-budget.mjs`：前台负载 p95 **0.3838 ms**，预热和采样窗口均为 **30/30** 会话推进；独立吞吐用时 **136.949 ms** 全部确认 **30 MiB**（219.06 MiB/s）。仅代表本地 release 测量，不替代桌面或固定 macOS runner 的验收。

- 标签栏显示的编号、溢出列表与按键导航需继续对照；通过快捷键测试不能推出视觉已经一致。
- 保留默认并发工作区测试和独立 release 门禁。真实键盘、跨平台桌面、视觉和日常使用验收另计。

### G3 视觉证据核对（2026-11-29）

`parity/screens.md` 的 P3 清单有 29 个不同的 `workspace.*` 行 ID。按完整 ID 与仓库根的 `parity/screens.json` 对照，只有 `workspace.titlebar.default` 位于 `referenceScreens`，没有一个位于 `screens`。本机该标题栏的 Windows 参照来自提交 `4771dca2`（暗色、800×600、100%），不是当前两端一组截图。这是注册项核对，不能据此推断 28 个产品功能缺失，也不能把参照图计作已通过。

清单外的 `workspace.first-screen` 有单独的捕获和比对路径。[首屏第二轮复核](P3-05-first-screen.md)记录暗色 SSIM 0.9118、浅色 0.9135，均低于 0.97。`first_screen_capture/seed.rs` 仍生成 POSIX shell 脚本；既有 Windows 标题栏截图不能代替 Windows 首屏对照。下一次分屏导航取证应固定同一个双窗格组和相邻独立标签，保留两端的活动窗格、标签编号及溢出列表状态，而不是只截单标签首屏。
