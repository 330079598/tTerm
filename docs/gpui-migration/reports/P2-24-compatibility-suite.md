# P2-24 兼容性回归套件（B1 夹具扩展与 B2 公开 API 套件）

- 日期：2026-12-08
- 范围：P2-24 兼容性回归套件。B1 新增两组回放夹具并接入已有回放测试，B2 新增直接驱动 `tterm_terminal` 公开 API 的无头套件。
- 平台：macOS 27.2 arm64 本机（无窗口、无 PTY、无 SSH）。Windows 与 Linux 的 CI 运行待生效，本文不据此签收 G2/G3。
- 改动文件：`crates/tterm-terminal/tests/compatibility.rs`（新建）、`scripts/terminal-reference/fixtures.mjs`、`crates/tterm-terminal/tests/fixtures/replay/{reflow,hyperlinks}.{ansi,bin,diff,screen}`、`crates/tterm-terminal/tests/replay.rs`、`crates/tterm-terminal/tests/fixtures/replay/README.md`（B1 部分）与本报告。

## 结论

完成本卡允许的自动化部分。P0-11 的 8 组回放夹具扩展到 10 组，并新增 10 个公开 API 兼容性测试，覆盖卡要求的全部场景：宽字符、组合字符、emoji、备用屏幕、滚动区域、真彩色与 SGR、自动换行、重排、OSC 8 超链接，以及 P0-15 的 D1、D2 和两处原型优于 Tauri 的行为。U1 的宽度取舍已明确决定并写成断言。

没有修改终端实现、`Cargo.toml`、`Cargo.lock`、`package.json`、`status.md` 或 `feature-matrix.md`；没有新增依赖。套件由 `.github/workflows/check.yml` 的 `cargo test --workspace` 覆盖，因此会随 CI 在 macOS、Linux、Windows 三个平台运行，但本轮只在 macOS 本机实际执行过，跨平台结果仍待 CI 证据。

## 改动

### B1：回放夹具扩展

`scripts/terminal-reference/fixtures.mjs` 新增两组完全合成的字节流，由同一脚本生成 `.bin`、`.ansi`、`.screen`：

| 夹具 | 内容 | `.diff` |
| --- | --- | --- |
| `reflow` | 40 列软换行的 46 字符行、CRLF 硬换行、24 列窄化重排、50 列加宽重排、宽度 50 时 `中文` 重复后的右边界换行 | 空（与 xterm.js 一致，0 条差异） |
| `hyperlinks` | OSC 8 跨软换行、ST 与 BEL 两种终止符、显式 `id=`、无 `id=` 探针（快照前清除）、相邻链接直接切换与关闭、24↔50 列重排后保留 | 空（0 条差异） |

`crates/tterm-terminal/tests/replay.rs` 的 `NAMES` 加入 `"reflow"`、`"hyperlinks"`，两组因此同时参与逐帧回放、逐字节拆分回放和逐格 `.screen`/`.diff` 比较。夹具目录 README 的分类表补两行，写明覆盖范围与 0 条差异。没有改动 `.diff` 的生成规则，也没有让生成脚本刷新期望。

### B2：公开 API 兼容性套件

`crates/tterm-terminal/tests/compatibility.rs`（731 行，测试文件不受 800 行上限约束，仍在限内）只使用 `tterm_terminal` 的公开 API：`Terminal::{new, write, resize, snapshot, modes, grid_size, is_mouse_reporting}`、`Snapshot::{rows, cursor, modes, grid, history_size}`、`Cell::{ch, attributes, foreground, background, underline_color, hyperlink, zerowidth}`、`color::{Color, NamedColor, Rgb}`、`Underline`、`Modes`、`GridSize`。它不读内部字段、不构造 Alacritty 类型，也不依赖 Tauri 或 GPUI。

| 测试 | 覆盖 |
| --- | --- |
| `unicode_width_combining_and_u1_unicode17_lock` | CJK、全角 ASCII、`e`+U+0301、`a`+U+0308、Hangul Jamo 同格、emoji、VS16、ZWJ、肤色、区域指示符旗帜；U1 的 U+1FAE0 宽度锁 |
| `alternate_screen_1049_and_47_preserve_and_restore_main_screen` | `?1049h/l` 的主屏单元格、光标与 `ALT_SCREEN` 双向验证；`?47h/l` 的当前行为 |
| `decstbm_scroll_region_preserves_outside_lines` | `CSI 2;5r` 只滚动区域内、保留页眉页脚；`CSI r` 复位区域并把光标归位 |
| `d1_cuu_and_cud_cross_scroll_region_margins_pinned` | D1：无原点模式下 CUU/CUD 越过 DECSTBM 边界（与 `margin-motion.diff` 完全一致） |
| `d2_uk_charset_and_dec_special_graphics_pinned` | D2：`ESC ( A` 后 `#` 仍是 `#`；`ESC ( 0` 把 `lqk` 画成 `┌─┐`；`ESC ( B` 恢复 ASCII |
| `sgr_colors_attributes_and_underlines` | 6 种 SGR 属性、ANSI 命名色、`38/48;5;N`、`38/48;2;R;G;B`、`4:1`–`4:5` 五种下划线、`58;2` 下划线色 |
| `autowrap_reflow_cjk_margin_and_grid_clamp` | 软换行置 `wrapline`、硬换行不置；24 列窄化与 50 列加宽的重排；5 列时宽字符换行；`GridSize` 下限与 1×0 重排 |
| `osc8_hyperlinks_wrap_switch_resize_and_reset` | 跨软换行的链接、ST/BEL、显式与自动 `id`、相邻切换、关闭、重排保留、RIS 清除与 DECSTR 不清除 |
| `mouse_reporting_modes_activate_without_sgr_1006` | `?1000/?1002/?1003` 各自点亮 `MOUSE_REPORT_CLICK`/`MOUSE_DRAG`/`MOUSE_MOTION`，`SGR_MOUSE` 保持关闭，逐项关闭生效 |
| `deccolm_132_column_toggle_clears_visible_screen` | `?3h` 与 `?3l` 都清空可见屏、归位光标且不改变列数 |

断言刻意写得能读出“为什么”：`row_text` 跳过宽字符占位列，所以每个 Unicode 行读回来必须等于写入的原始行；`cell()` 逐列断言 `wide`/`wide_spacer`/`leading_wide_spacer`/`wrapline`；超链接断言 `(id, uri)` 对，而不是只比较字符串前缀。所有“与规范或 xterm.js 不同”的期望都标了 *pinned*，并写明上游修复时必须显式复核。

## U1 决定：保留 Alacritty / `unicode-width 0.2.2` 的 Unicode 17 宽度

**决定：保留 Unicode 17 宽度表，不降级到 xterm.js 的 Unicode 11。**

依据：

- 模型只从 `alacritty_terminal` 0.26.0 获得宽度，它固定的 `unicode-width 0.2.2` 声明 `UNICODE_VERSION = (17, 0, 0)`。降级意味着在模型外面再包一层宽度表，让解析器和显示对同一字符给出两种宽度，这正是 P0-06 决策 007 要避免的分叉。
- U+1FAE0（🫠）在 Unicode 14 起为 East Asian Wide，宽度 2 符合当前标准；Unicode 11 的宽度 1 是参照实现落后，不是新终端的行为缺陷。
- 用户可见代价只有 P0-11 记录的 4 条记录（宽度、占位列、竖线列、光标列），且是“新终端更正确”的方向。降级会把新字符再次挤成半格，并让 ZWJ/肤色等序列的列数与字体绘制更容易错位。
- 因此 `unicode.diff` 的 4 条差异保持为已审阅的预期，`generate.mjs` 的参照端仍跑 Unicode 11；任何一方改变都必须由 `.diff`/测试失败触发复核。

锁定的断言在 `unicode_width_combining_and_u1_unicode17_lock` 末尾：`🫠` 的 `attributes.wide == true`、下一列 `wide_spacer == true`、`|` 落在列索引 2（0 起）、光标列索引 3。若有人把宽度改回 1，`|` 会落在列索引 1，测试立即失败。

## 差异跟踪：D1、D2 与两处原型优势

| 编号 | 现状 | 测试 | 处理 |
| --- | --- | --- | --- |
| D1 | 无原点模式时 CUU/CUD 用 `goto` 夹到整屏，而不是 DECSTBM 区域边界：`X` 落在第 1 行、`Y` 落在第 8 行（区域为 3..5） | `d1_cuu_and_cud_cross_scroll_region_margins_pinned` | 固定当前 Alacritty 0.26.0 行为，与 `margin-motion.diff` 一致；注释写明上游修复会使断言失败，必须显式复核，而不是自动刷新期望 |
| D2 | vte 0.15.0 只有 `Ascii` 与 `SpecialCharacterAndLineDrawing` 两种字符集，`ESC ( A` 选 ASCII，`#` 仍是 `#`（xterm.js 画 `£`） | `d2_uk_charset_and_dec_special_graphics_pinned` | 同上；`.diff` 中 `charset-replies` 的 2 条差异与本测试一一对应，DEC 图形与 `ESC ( B` 恢复独立断言 |
| 原型优势 1 | 只开 `?1000/?1002/?1003`、不开 `?1006` 时仍点亮对应的鼠标上报模式，`SGR_MOUSE` 保持关闭 | `mouse_reporting_modes_activate_without_sgr_1006` | 保留为回归；Tauri 版因只订阅 `onData` 而收不到 X10 上报（P0-15） |
| 原型优势 2 | `?3h`/`?3l` 按 VT100 清空可见屏并把光标归位，且不改变列数 | `deccolm_132_column_toggle_clears_visible_screen` | 保留为回归；Tauri 版切换 132 列时残留上一屏（P0-15） |

### 本轮新增的、与任务描述不同的观察

1. **`?47h`/`?47l` 在锁定的解析器里是空操作。** vte 0.15.0 的私有多模式表只把 `1049` 映射为 `SwapScreenAndSetRestoreCursor`，`47`/`1047` 是 `Unknown`，Alacritty 0.26.0 直接丢弃。xterm.js 的 `InputHandler` 把 `47`、`1047`、`1049` 一起处理，任务卡据此期望 47 能切换备用屏幕并恢复主屏；实际模型不会切换。测试因此固定“47 被忽略、主屏内容与光标一字不差”的今天行为，并在注释里写明：支持 47 需要上游新增模式，届时该测试会失败并触发审阅。这是卡内发现的**上游功能缺口**，不是本轮引入的缺陷，也不阻塞其他场景。
2. **`CSI ! p`（DECSTR）同样未实现。** 超链接测试分别验证：`ESC c`（RIS）会重置光标模板，之后写入的单元格没有链接；`CSI ! p` 不会关闭链接，后续文字仍带同一 `(id, uri)`。两半都固定，未来实现 DECSTR 时第二半会失败，提醒复核。
3. **区域指示符（旗帜）是两列宽 1。** Unicode 的 East Asian Width 对 `U+1F1E6..U+1F1FF` 是 Neutral，`unicode-width` 返回 1，所以 `🇨🇳` 占两格、由字体负责合成；这与 xterm.js 一致（`unicode.diff` 中没有该行差异）。

以上三点都只记录，不在本卡修改模型或上游；新增的 pinned 断言保证行为变化必须显式审阅。

## 验证

环境：macOS 27.2 arm64，rustc `1.99.1 (58cf8f9c3 2026-10-13)`，cargo `1.102.0 (b5c018a28 2026-12-01)`，Node `v24.20.0`。全部命令从仓库根目录执行。

### `node scripts/terminal-reference/generate.mjs --check`

```text
checked session: 8 frames, 44x9, unicode=11
checked unicode: 3 frames, 40x10, unicode=11
checked alternate-restored: 4 frames, 40x8, unicode=11
checked alternate-active: 2 frames, 40x8, unicode=11
checked scroll-region: 3 frames, 40x8, unicode=11
checked margin-motion: 2 frames, 40x8, unicode=11
checked attributes: 6 frames, 40x8, unicode=11
checked charset-replies: 2 frames, 40x8, unicode=11
checked reflow: 7 frames, 50x10, unicode=11
checked hyperlinks: 8 frames, 50x10, unicode=11
reference: 10 fixtures; /Users/stone/Code/rust/tTerm/crates/tterm-terminal/tests/fixtures/replay/; no application or DOM opened
```

退出码 0。两组新夹具都按 Unicode 11 参照校验通过，没有打开应用或 DOM。

### `cargo test -p tterm-terminal --test compatibility --test replay -- --nocapture`

```text
running 10 tests
test sgr_colors_attributes_and_underlines ... ok
test deccolm_132_column_toggle_clears_visible_screen ... ok
test mouse_reporting_modes_activate_without_sgr_1006 ... ok
test d2_uk_charset_and_dec_special_graphics_pinned ... ok
test unicode_width_combining_and_u1_unicode17_lock ... ok
test alternate_screen_1049_and_47_preserve_and_restore_main_screen ... ok
test d1_cuu_and_cud_cross_scroll_region_margins_pinned ... ok
test autowrap_reflow_cjk_margin_and_grid_clamp ... ok
test decstbm_scroll_region_preserves_outside_lines ... ok
test osc8_hyperlinks_wrap_switch_resize_and_reset ... ok

test result: ok. 10 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s

running 3 tests
test recording_preserves_microseconds_and_rejects_invalid_frames ... ok
test dec_column_mode_set_and_reset_clear_the_visible_screen ... ok
replay session: 0 changed records
replay unicode: 4 changed records
replay alternate-restored: 0 changed records
replay alternate-active: 0 changed records
replay scroll-region: 0 changed records
replay margin-motion: 5 changed records
replay attributes: 0 changed records
replay charset-replies: 2 changed records
replay reflow: 0 changed records
replay hyperlinks: 0 changed records
test replay_matches_xterm_or_the_exact_documented_differences ... ok

test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.03s
```

两组新夹具都是 0 条差异，其余差异与 P0-11 的已审阅结果逐条相同（unicode 4、margin-motion 5、charset-replies 2）。

### `cargo clippy -p tterm-terminal --all-targets -- -D warnings`

```text
    Checking tterm-terminal v0.1.0 (/Users/stone/Code/rust/tTerm/crates/tterm-terminal)
    Finished `dev` profile [unoptimized + partial debuginfo] target(s) in 0.31s
```

退出码 0，无新增 `allow`/`expect`。

### `cargo fmt --all --check`

```text
（无输出，退出码 0）
```

补充说明：任务卡里的按文件形式 `cargo fmt --check -- <两个文件>` 由 cargo-fmt 解释成“连同该包默认目标一起格式化”，因此会把并发进行中的其他改动也纳入检查。本轮该形式报告了 `crates/tterm-terminal-view/src/view/self_check_tests.rs`（本卡未拥有的未跟踪文件，属于另一项进行中的工作）的格式差异；本卡没有改动它。直接对两个本卡文件运行 `rustfmt --edition 2024 --check crates/tterm-terminal/tests/compatibility.rs crates/tterm-terminal/tests/replay.rs` 退出码 0，`cargo fmt -p tterm-terminal --check` 与 CI 使用的 `cargo fmt --all --check` 也都是 0。

### 另外执行

- `node scripts/check-file-size.mjs`：`file-size: 2083 files within their limits`，退出码 0。新测试文件 731 行，低于 800 行上限，且测试文件本就不在限制范围。

## 平台范围与未验证

- 本轮只在 **macOS 27.2 arm64** 本机执行；自动化不涉及窗口、PTY、SSH、字体、输入法或像素。
- **Windows 与 Linux 未在本轮执行。** `.github/workflows/check.yml` 在三个平台的矩阵上运行 `cargo test --workspace`，加上本文件后套件会随之覆盖 Windows 与 Linux；跨平台 CI 证据待实际运行，本报告不以本机结果代替。
- 不涉及 G2/G3 签字，也没有把功能矩阵标为“对齐”。
- 未验证：字体 shaping 与 emoji 合成后的像素、真实输入法、不同 DPI、真实会话输出。网格与属性一致不代表绘制一致（P0-11 的 V1 Jamo 绘制问题仍是遗留项）。
- `?47`/`?1047` 与 DECSTR 的缺口需要上游修改，本卡只固定现状，未实现。

## 遗留

- U1：保留 Unicode 17；若决策人改为对齐 xterm.js，需同时改 `unicode.diff` 与本测试的 U1 段，两者都必须显式审阅。
- D1、D2、`?47`、DECSTR：均为上游 `alacritty_terminal` / `vte` 行为，本卡不修。它们的失败即评审触发器。
- 上游升级（P0-06 的 U-01 一类的复核卡）必须重跑本套件与 `generate.mjs --check`，并逐条确认 pinned 期望。
