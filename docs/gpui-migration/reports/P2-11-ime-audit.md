# P2-11 输入法四修复审计

- 日期：2026-11-29
- 基线：HEAD `8ff68954`（2026-11-28）。工作树已有 `ime_tests.rs` 与 `status.md` 的未提交修改，本报告未触碰。
- 范围：只读审查 `imeContextReset.ts`、`imeCursorGuard.ts`、`imeEarlyInput.ts`、`imeFocusRepair.ts` 及其测试，对照 `tterm-terminal-view` 的输入、组合与键盘实现。未改代码，未运行测试或验收，未更新状态。
- 结论：P2-11 进行中，未签收；本报告不是 G2 通过证据。

## 证据边界

| 类别 | 内容 | 能证明什么 |
| --- | --- | --- |
| 此前人工证据（2026-11-07） | [P0-13](P0-13.md)：stone 在 Windows 人工完成中文输入、复制、粘贴步骤 1–3，通过，未附截图。 | 旧原型在 Windows 的基础中文输入；不覆盖候选框、缩放、多屏、macOS/Linux。 |
| 此前人工证据（2026-11-07） | [P0-15](P0-15.md)：Windows 原型，真实 IME 预编辑与候选窗跟随光标，截图 `assets/P0-15/manual/gpui-ime-preedit.png`（`556ec5cc`）。 | 旧原型的一次 Windows 候选框观察；不是当前 HEAD，也不是 P2-11 矩阵。 |
| 当前 HEAD 自动证据 | 四组 jsdom 测试与 GPUI `view::ime_tests`、`view::input_tests`。 | 事件、字节与几何断言；不启动系统 IME，不显示真实候选窗，不覆盖多屏/DPI。 |
| 工作树自动证据（协调者核对） | 工作树中的 15 个 IME 测试。 | 仍是自动测试覆盖，不是物理 IME 验收；不显示真实候选窗，也不覆盖多屏/DPI。 |
| 未执行 | [P2-07](P2-07-search-parity.md) 的 macOS 拼音三步、[P2-06-07](P2-06-07-live-acceptance.md) 的桌面操作卡。 | 仍为 `[人工] 未验证`，不能据此签收。 |

P0-13、P0-15 都是 2026-11-07 的旧证据。协调者在 Windows 工作树运行 `cargo test --workspace --lib view::ime_tests::`，15 项通过，其中 `blur_then_refocus_drops_the_marked_range_before_a_fresh_composition` 是相对于 `8ff68954` 新增的用例。这些结果不是物理 IME 证据。

## 总表

| 修复 | 判定 | 原生对应 | 主要未解决 |
| --- | --- | --- | --- |
| `imeContextReset` | 仅 WebView 需要 | 无等价补丁；原生 `text_for_range` 返回空，不暴露已提交文本 | macOS 拼音控制键后的前导空格未实测 |
| `imeCursorGuard` | 一半 WebView、一半终端层 | 锚定、短暂隐藏、候选几何在原生重写 | 真实候选窗、边缘翻转、跨 DPI/多屏未实测 |
| `imeEarlyInput` | 仅 WebView 需要 | 原生走 `prefer_character_input` 与 `EntityInputHandler` | 真实 GPUI 窗口中的标点、数字、Caps Lock 与提交去重待验 |
| `imeFocusRepair` | 仅 WebView2/TSF 需要 | 无对应实现；原生只处理焦点报告与组合清理 | Windows 激活后 IME 是否脱附未实测 |

## 1. `imeContextReset.ts`

**参考行为。** macOS 拼音在提交“是的”后，如果按 Ctrl+J、方向键、Tab、Backspace 或 Escape，再输入数字/拉丁字母，旧 Tauri 版会因隐藏 textarea 仍保留“是的”而让 IME 插入前导空格，得到“ 2”。目标行为是只发送“2”。实现只在 xterm 已发出控制字符/序列时清空 textarea；可打印键保留上下文；存在未完成的 229 键 diff 时不清空，避免被读成删除并发送 DEL。

**WebView 专属机制。** 操作系统 IME 把隐藏 textarea 中光标前的文本当作上下文；xterm.js 只在 Enter 和 Ctrl+C 清空它。原生端没有 textarea，也没有这套 DOM 上下文。

**原生需求。** 不需要移植清空逻辑，但终端层不能把已提交文本或回滚区暴露成 IME 上下文，也不能因控制键产生前导空格。原生 `tterm-terminal-view/src/view/ime.rs` 的 `text_for_range` 固定返回空串并把 adjusted range 设为 `0..0`，`selected_text_range` 固定为 `0..0`；`replace_text_in_range` 清空组合、清选区、滚到底并只发送一次 UTF-8。覆盖测试：`view::ime_tests::utf16_candidate_offsets_use_the_shaped_preedit_without_exposing_scrollback`（空 `text_for_range`、`0..0`、备用屏幕不暴露回滚）、`preedit_is_visible_without_writing_and_commit_writes_utf8_once`、`cancel_and_reset_remove_preedit_without_committing`。

**缺口与下一次物理检查。** 没有原生测试验证“提交中文 → Ctrl+J/方向/Tab/Backspace/Escape → 数字/字母”不产生前导空格；`text_for_range` 返回空对各家 IME 的实际影响也未测。需在 macOS 简体拼音/五笔与 Windows 微软拼音上逐项对照 Tauri：观察可见候选窗与最终文本，并以最终 PTY 字节确认没有前导空格；不依赖 DOM 事件或 WebKit 顺序。P0-16 的 Linux X11/Wayland、fcitx5/ibus 矩阵仍按决策 016 推迟到 Linux 发布前。

## 2. `imeCursorGuard.ts`

**参考行为。** 组合开始后候选窗固定在起始单元格，不跟随 TUI 的 spinner、状态行或输出洪峰；光标短暂隐藏（小于 500 ms）时锚到最后可见位置，长时间隐藏时锚到当前光标。Windows 在 `compositionstart` 之前就会读取 Chromium 报告的 caret rect，所以隐藏 textarea 必须在安装、聚焦、resize、单元格尺寸变化及长隐藏结束时都放到屏幕内，不能留在 `left: -9999em` 的左上角。

**WebView 专属机制。** 该补丁直接替换 xterm 6 的 `_syncTextArea`、`_compositionHelper.compositionstart` 与 `updateCompositionElements`，并注册 DECTCEM（`CSI ? 25 h/l`）解析器，操作隐藏 textarea 的 CSS 位置。没有这些私有对象时补丁是 no-op。

**原生需求。** 锚定与短暂隐藏是终端层需求，不是 WebView 专属。原生在 `view/composition.rs` 中实现 `TRANSIENT_HIDE = 500ms`、`Composition::refresh`（可见时记 `last_visible`，隐藏时记 `hidden_since`，据此算 `resting`）、`Composition::update`（首个预编辑文本把 anchor 固定为 `resting`）和 `Composition::bounds`（anchor + 显示偏移，行钳制到网格）。`view/ime.rs` 的 `prepare_ime` 生成 `PreeditPaint` 与 `CandidateGeometry`（锚点、预编辑宽度、scale factor），仅在几何变化时 `invalidate_character_coordinates`；`view/prepare.rs` 每帧调用 `composition.refresh` 后调用 `prepare_ime`。

**原生覆盖。** `view::ime_tests::composition_anchor_ignores_output_cursor_moves`、`hidden_cursor_uses_last_visible_cell_only_during_transient_hide`、`candidate_coordinates_include_element_origin_and_resize`、`scrolling_history_moves_the_preedit_anchor_with_its_grid_row`、`unchanged_candidate_geometry_does_not_request_platform_updates`、`preedit_bounds_follow_grid_origin_scroll_and_font_metrics`、`preedit_paints_background_and_underline_at_the_candidate_anchor`。

**缺口与下一次物理检查。** 这些测试只证明 GPUI 测试窗口里的几何与重绘计数，不证明操作系统候选窗位置。未覆盖：真实候选窗在 Windows/macOS 的落点、屏幕右下边缘翻转、锚点滚出视口后的完整重定位（当前只钳制到网格边界）、组合中 resize/缩放/字体变化、跨显示器不同 DPI、预编辑内左右移动与候选翻页。另需按 [gpui-patches 3.1](../gpui-patches.md) 实测 Windows 只带 `GCS_CURSORPOS` 的组合事件；若预编辑光标或候选框停在旧位置，按决策 007 用 `[patch.crates-io]` 补 `gpui-pre-windows`，不 fork 整个 Zed。物理检查应在 Windows 和 macOS 各做一次：vim/tmux/Claude Code/Codex 的隐藏光标与持续输出、滚动、resize、字号/缩放、跨屏、右下角组合；以可见候选窗的位置和最终 PTY 字节为准，不读取 DOM 事件。

## 3. `imeEarlyInput.ts`

**参考行为。** WKWebView（macOS）对某些标点和数字先发 IME 的 `insertText`，再发同一次按键的 keydown。xterm 的 keydown diff 此时已看不到新文本，而 input 处理器在 `_keyDownSeen` 为真时跳过，于是文本丢失。触发条件是另一个键仍按下：按住 Shift 输入“？！：”、快速输入时前一个键未释放，或 Caps Lock 在 macOS 上持续为按下状态。修复只在没有待处理 229 diff、非组合、非发送组合时清除 `_keyDownSeen`，让 xterm 的 input 路径接收文本；Chromium 的 keydown 先行顺序保持原样。

**WebView 专属机制。** DOM `input`/`keydown` 顺序、xterm 私有 `_keyDownSeen` 和隐藏 textarea 都是 WebView 实现细节。原生 GPUI 没有这套事件顺序。

**原生需求。** 终端层仍需保证“IME 提交只发送一次、按键不重复发送”。原生 `view/keyboard.rs` 的 `on_key_down` 在 `prefer_character_input` 时直接返回，组合中或确认 Enter 时抑制按键；`on_key_up` 抑制已消费的键；`view/ime.rs` 的 `replace_text_in_range` 只发送一次提交；`view/input_handler.rs` 的 `TerminalInputHandler` 转发同一输入处理器，并关闭 macOS 长按重音菜单。测试：`view::input_tests::character_preference_and_unhandled_shortcuts_propagate`、`view::ime_tests::composing_keys_and_confirmation_enter_never_reach_the_shell`、`commit_is_not_bracketed_and_the_next_enter_still_executes`、`mouse_candidate_commit_does_not_consume_the_next_enter`、`preedit_is_visible_without_writing_and_commit_writes_utf8_once`。

**缺口与下一次物理检查。** 真实 macOS WKWebView 的“input 先于 keydown”顺序不影响原生，但真实 GPUI/系统 IME 是否会把同一次提交同时走 `replace_text_in_range` 和按键路径未实测；Shift 标点、Caps Lock、快速输入、候选鼠标选词后的下一次 Enter 都只有合成事件测试。物理检查不读取 DOM 事件，也不依赖 WebKit 顺序：在 macOS 拼音/五笔与 Windows 微软拼音上观察可见候选窗的确认动作与最终 PTY 字节，确认一次提交只产生一组字节、下一次 Enter 只执行一次。

## 4. `imeFocusRepair.ts`

**参考行为。** Windows WebView2 在窗口重新激活后，TSF 可能不再绑定到获得焦点的 textarea：按键仍到达页面，但没有 `compositionstart`，候选窗没有 caret 可锚定而落到屏幕左上角，结果以普通 `insertText` 到达。修复在窗口激活后 150 ms 调用宿主的 `repair_ime_focus`，把原生焦点移出 WebView 再移回；在组合外收到汉字/假名/谚文时 50 ms 后同样修复；修复期间 500 ms 内压住 1004 焦点报告。

**WebView 专属机制。** 这是 WebView2/TSF 的 `ITfThreadMgr::SetFocus` 与跨进程 `WM_ACTIVATE` 时序问题。Tauri 命令 `src-tauri/src/ime_focus.rs::repair_ime_focus` 通过 `SetFocus` 父窗口和 `MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC)` 重新绑定；原生 GPUI 没有 WebView2，因此不存在这条 `MoveFocus` 修复路径；其 TSF 内部状态不在本报告的观测范围内。

**原生需求。** 不需要移植 `repair_ime_focus`。原生只需正确处理窗口激活/失焦：`view/keyboard.rs` 的 `observe_input_focus` 订阅 focus、blur 与窗口激活，`focus_changed` 在失焦时清空组合、预编辑、已消费键并停止闪烁，按 1004 模式发送 `CSI I`/`CSI O`（`crates/tterm-terminal-view/src/input/focus.rs::focus_report`）；`view/mod.rs` 的 `set_visible(false)` 与 `clear()` 也清理组合与预编辑。覆盖测试：`view::input_tests::focus_reports_are_emitted_only_when_requested`、`view::ime_tests::blur_and_hidden_views_clear_preedit`。

**缺口与下一次物理检查。** 没有原生测试证明 Windows 激活后 GPUI 的 IME 仍绑定、候选窗仍锚定；也没有类似“组合外汉字”的检测或修复路径。需在 Windows 上实测：组合中切到别的窗口再切回、锁屏/解锁、RDP 重连后重新组合；以可见候选窗是否跟随光标、最终 PTY 字节是否只出现一次为准，并检查 1004 焦点报告有无多余输出。不读取 DOM 的 `compositionstart`，也不依赖 WebKit 顺序。macOS 的窗口切换同样做可见候选窗与最终字节回归。若 GPUI 也出现脱附，应按决策 007 评估平台补丁，而不是照搬 WebView 的修复。

## P2-11 验收缺口

- **平台矩阵。** P0-16、P0-18 按决策 015 并入 P2-11；P2-11 要求先在一个平台完成 P0-18 第 1、2 项（系统/第三方中文输入法、不同缩放的多屏、分数缩放、字体回退），另一个平台待补。本报告没有完成任何一项真实桌面测试；P0-16 的 Linux 输入法矩阵按决策 016 推迟到 Linux 发布前。
- **字体回退与 DPI。** 现有无头测试只覆盖单元格测量与缩放取整（`view::font::tests::cells_follow_the_xterm_renderer_rounding`、`view::font::tests::the_model_cell_size_rounds_to_device_pixels`；`view::terminal_font_tests` 覆盖共享字体变化），没有真实 CJK、emoji、Nerd Font 回退或跨屏 DPI 下的预编辑/候选窗位置。
- **进行中，未签收。** 四修复的“WebView 专属/终端层需要”判断已给出，但真实输入法、候选窗、跨屏、字体回退和重复发送都缺少物理证据。P2-11 仍是 G2 停止条件之一，本报告不构成 G2 通过。
