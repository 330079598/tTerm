# P2-25 终端性能与内存自检（自动化部分）

- 日期：2026-12-08
- 平台：macOS 27.2（Build 26B123）arm64，Mac16,10 / Apple M4，10 个逻辑 CPU，32 GiB 内存
- 工具链：rustc 1.99.1 (58cf8f9c3 2026-10-13)，由 `rust-toolchain.toml` 固定；Node v24.20.0；pnpm + Prettier 3.9.9 + ESLint 10.11.0
- 提交：`56fc5dd7`（`56fc5dd77b91eca90b4ba20ad20a46ff51d0c5d9`）。运行时工作树另有未提交改动：P2-24 兼容性夹具、P2-25 自检测试，以及并行的启动解锁（A3）工作；本卡没有修改这些文件。
- 入口：`node scripts/perf/gpui-p2-25-self-check.mjs`
- 范围：P2-25 中不依赖 Tauri 基线、可在本机无头运行的部分（[决策 015](../decisions/015-trim-p0.md) 第 5 条）：release 帧预算与后台吞吐、持续输出与重排的内存有界、视图层重绘/可见性/尺寸/鼠标自检。无 GPU、远程桌面、睡眠唤醒等物理与桌面环境项仍未验证，见文末。

## 结论

三步自检在 2026-12-08 10:20、10:21、10:22 三次完整运行中全部通过（`P2-25 self-check: PASS, 3 of 3 steps`，退出码 0），所有数值都在既有门槛内：

- release 前台帧 p95 为 **124 µs**（10:20 为 138 µs、10:22 为 121 µs），远低于 16,667 µs 预算。
- release 后台吞吐把 30 MiB 在 **222,470 µs** 内全部 applied、acknowledged、parsed（10:20 为 155,081 µs、10:22 为 156,804 µs），低于 500,000 µs 截止，速率 134.85 MiB/s（10:20 为 193.45、10:22 为 191.32 MiB/s），高于 60 MiB/s。
- 5 轮持续输出的 `delta_from_warmup` 最大 **2,022 字节**，低于 524,288 字节（512 KiB）上限；三次运行的 live bytes 完全相同。
- 50 轮 P2-22 重排/备用屏幕压测的 `delta` 为 **-3,491,120 字节**（结束时低于填充基线），没有增长、没有挂起、主屏标记全程保留。
- 视图层 7 个测试全部通过，覆盖闪烁缓存复用、单行 damage 增量 shaping、隐藏/失焦/空闲零唤醒、尺寸上报去重与钳制、X10/SGR 鼠标编码。

本报告只证明上述自动化项。`sustained_30min_memory_soak` 的默认 1800 秒真实长跑、无 GPU/RDP 桌面、显示环境变化、G2 一周人工日常使用，以及 P5-07 的跨平台 Tauri 对比**都没有执行**，不能据此签收 G2 或 P2-25 的全部验收。

## 自检入口

`scripts/perf/gpui-p2-25-self-check.mjs`（新建，ESM，`#!/usr/bin/env node`）按顺序运行三步，前一步完全退出后才启动下一步，因此 release 双测量不会与后面的 cargo 测试争用机器：

| 步骤 | 名称 | 命令 |
| --- | --- | --- |
| 1/3 | release 帧预算与后台吞吐 | `node scripts/perf/gpui-release-frame-budget.mjs` |
| 2/3 | 持续输出与重排内存自检 | `cargo test -p tterm-terminal --test sustained_memory_self_check -- --nocapture` |
| 3/3 | 视图层自检 | `cargo test -p tterm-terminal-view self_check_tests -- --nocapture` |

脚本把子进程的 stdout/stderr 实时转发到当前终端，同时保留完整副本用于摘要；结束时打印每步的名称、PASS/FAIL、耗时秒数，以及提取出的证据行（`P2-02 foreground frames:`、`P2-02 background throughput:`、`p2-25-memory:`、`p2-25-resize:` 和所有 `test result:` 行）。

失败关闭：任一步退出码非零、被信号终止、无法启动，或输出里缺少该步要求的证据前缀，整个脚本都以非零退出。步骤 1 内嵌的 `gpui-release-frame-budget.mjs` 保留它自己的全部校验（测试名、单独运行、证据完整性），本脚本不重复放宽任何一项。

## 2026-12-08 10:21 运行（主测量）

```text
P2-25 self-check summary
========================
1/3 release frame budget and background throughput: PASS in 2.0s
2/3 sustained memory and resize self-check: PASS in 1.5s
3/3 view-layer self-check: PASS in 0.7s

P2-25 self-check: PASS, 3 of 3 steps
```

### Release 帧预算（P2-02）

| 字段 | 实测 | 门槛 |
| --- | --- | --- |
| `baseline_frames` | 120 | 必须为 120 |
| `loaded_frames` | 120 | 必须为 120 |
| `loaded_p95_us` | **124** | ≤ 16,667 µs |
| `frame_window_acked` | **2,771,600 字节** | > 0 |
| `frame_window_advanced` | **30** | > 0（30 个后台会话都要有进展） |
| `warmup_advanced` | **30 / 30** | 必须为 30 |

同一证据行里的补充数值：baseline p50=111.25 µs、p95=152.583 µs；30 个后台解析器负载下 p50=113.458 µs、p95=124.791 µs；`snapshots=253 frames=253`；`frame_window=14.207667ms`，该窗口处理 2,771,600 字节（约 186.04 MiB/s）；`warmup_acked=22910800`；整次 fixture 移动 `bytes=25830000`；`snapshot_wait=2.838µs` 总计，`snapshot_hold=7.098822ms` 总计、单次最大 150.292 µs。证据行原文：

```text
P2-02 foreground frames: baseline p50=111.25µs p95=152.583µs; 30-background p50=113.458µs p95=124.791µs; snapshots=253 frames=253; baseline_frames=120 loaded_frames=120 loaded_p95_us=124; bytes=25830000; warmup_acked=22910800; warmup_advanced=30; frame_window=14.207667ms; frame_window_acked=2771600 (186.04 MiB/s); frame_window_advanced=30; snapshot_wait=2.838µs total, snapshot_hold=7.098822ms total / 150.292µs max over 120 snapshots
```

### Release 后台吞吐（P2-02）

| 字段 | 实测 | 门槛 |
| --- | --- | --- |
| `sessions` | 30 | 必须为 30 |
| `bytes` | 31,457,280（30 MiB） | 必须为 30 MiB |
| `applied` | 31,457,280 | 必须等于 `bytes` |
| `acknowledged` | 31,457,280 | 必须等于 `bytes` |
| `parsed` | 31,457,280 | 必须等于 `bytes` |
| `wall_us` | **222,470** | ≤ 500,000 µs |
| `rate_mib_s` | **134.85** | ≥ 60 MiB/s |
| `completed` | `true` | 必须完成 |

证据行原文：

```text
P2-02 background throughput: sessions=30 bytes=31457280 applied=31457280 acknowledged=31457280 parsed=31457280 wall_us=222470 rate_mib_s=134.85 deadline_us=500000 completed=true
```

### 重复运行（10:20、10:21、10:22）

同一个脚本在同一台机器上共跑了三次，全部通过，说明预算余量不是单次偶然：

| 指标 | 10:20 第一次 | 10:21 第二次 | 10:22 收尾验证 |
| --- | --- | --- | --- |
| `loaded_p95_us` | 138 | 124 | 121 |
| `frame_window_acked` | 2,952,000 | 2,771,600 | 2,919,200 |
| `frame_window_advanced` | 30 | 30 | 30 |
| `warmup_advanced` | 30 | 30 | 30 |
| `wall_us` | 155,081 | 222,470 | 156,804 |
| `rate_mib_s` | 193.45 | 134.85 | 191.32 |
| 结论 | PASS, 3/3 | PASS, 3/3 | PASS, 3/3 |

三次的帧 p95 在 121–138 µs 之间、吞吐在 155,081–222,470 µs（134.85–193.45 MiB/s）之间，属于同机后台噪声；全部远离 16,667 µs 与 500,000 µs / 60 MiB/s 的门槛。三次的内存、重排与视图层证据行逐字节相同。测量期间没有本仓库的 cargo/rustc 进程并行运行，但同一台机器上还有与本仓库无关的后台任务（见“运行记录”）。

### 持续输出内存有界（`p2-25-memory`）

稳态定义：80×24 主屏、2000 行回滚写满、备用屏幕进出、清屏并重新填满；随后每轮再写入 20,000 行（真彩色、中文/日文宽字符、OSC 8 链接、SGR 属性、软换行、每 2,500 行切换一次备用屏幕），最后回到同一稳态再读全局分配器计数。

| 轮次 | `live_bytes` | `delta_from_warmup` | 上限 |
| --- | --- | --- | --- |
| 1 | 6,274,250 | **0** | 524,288（512 KiB） |
| 2 | 6,274,250 | **0** | 524,288 |
| 3 | 6,274,250 | **0** | 524,288 |
| 4 | 6,276,245 | **1,995** | 524,288 |
| 5 | 6,276,272 | **2,022** | 524,288 |

最大增量 2,022 字节（约 0.39% 的 512 KiB 上限），且第 4、5 轮没有继续单调增长。三次完整运行的这五行数值完全相同。证据行原文：

```text
p2-25-memory: round=1 live_bytes=6274250 delta_from_warmup=0
p2-25-memory: round=2 live_bytes=6274250 delta_from_warmup=0
p2-25-memory: round=3 live_bytes=6274250 delta_from_warmup=0
p2-25-memory: round=4 live_bytes=6276245 delta_from_warmup=1995
p2-25-memory: round=5 live_bytes=6276272 delta_from_warmup=2022
test result: ok. 1 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 1.27s
```

`1 ignored` 是按设计忽略的 `sustained_30min_memory_soak`；本次没有运行它。

### P2-22 重排/重排压力（`p2-25-resize`）

50 轮循环，每轮依次重排到 80×24、40×12、120×36、1×1（由 `GridSize::clamped` 钳制为 2×1）、回到 80×24，写主屏标记，再进入备用屏幕、重排到 100×30、在备用屏上绘制/清屏、返回主屏并验证标记仍存在。

| 字段 | 实测 | 说明 |
| --- | --- | --- |
| `cycles` | **50** | 每轮 4 个压力尺寸 + 主尺寸 + 备用屏幕尺寸 |
| `live_before` | **6,274,090 字节** | 回滚写满且主屏标记可见后的基线 |
| `live_after` | **2,782,970 字节** | 50 轮结束、回到主屏后的 live bytes |
| `delta` | **-3,491,120 字节** | 低于 524,288 字节上限；负值表示结束时持有量低于填充基线 |

测试同时断言每轮光标都在模型上报的网格内、主屏标记在普通重排与备用屏幕重排后都保留、50 轮在 300 秒内完成（未挂起）。证据行原文：

```text
p2-25-resize: cycles=50 live_before=6274090 live_after=2782970 delta=-3491120
```

### 视图层自检（`self_check_tests`，7 passed）

```text
test result: ok. 7 passed; 0 failed; 0 ignored; 0 measured; 276 filtered out; finished in 0.02s
```

| 测试 | 覆盖 |
| --- | --- |
| `view::self_check_tests::a_blink_redraw_reuses_every_cached_row` | 闪烁相位切换只准备 1 帧：复用上一帧快照与行布局，不重新 shaping、不新增缓存 miss、不取新快照 |
| `view::self_check_tests::one_dirty_row_costs_one_miss` | 单行 damage：恰好 1 次 shaping miss，其余行全部复用；更新后的文本确实进入帧 |
| `view::self_check_tests::hiding_the_view_stops_blinking_and_wakes_nothing` | 视图隐藏后立即停止闪烁计时器；等待一个空闲窗口也不切换光标、不调度帧 |
| `view::self_check_tests::blinking_requires_every_active_condition` | 可见、聚焦、窗口活跃、绘制光标、程序未关闭闪烁——五个条件缺一不可 |
| `view::self_check_tests::idle_window_states_schedule_no_blink_frame` | 窗口失焦、`CSI ?12l`、`CSI ?25l` 三种空闲状态都不产生闪烁帧或唤醒 |
| `view::self_check_tests::a_resize_reports_only_real_grid_changes` | 首次 prepare 只上报一次网格；宽高各加 1 px 取整后网格不变则不再上报；4 px 被钳制为 2×1；真实尺寸变化才再次上报 |
| `view::self_check_tests::mouse_reports_follow_the_program_mode` | 仅 `?1000h` 时使用 X10 编码（含释放码 3）；`?1006h` 后全部报告切换为 SGR 编码 |

### 3 秒 soak smoke（明确不是 30 分钟 soak）

为确认 `sustained_30min_memory_soak` 的采样与证据路径可用，单独运行了 3 秒的冒烟版本：

```sh
TTERM_P2_25_SOAK_SECS=3 cargo test -p tterm-terminal \
  --test sustained_memory_self_check sustained_30min_memory_soak \
  -- --ignored --exact --nocapture
```

```text
p2-25-soak: elapsed_secs=3 samples=60 first_half_max=6264666 second_half_max=6264666 delta=0
test result: ok. 1 passed; 0 failed; 0 ignored; 1 filtered out; finished in 3.10s
```

这**只是 3 秒环境变量覆盖的 smoke**：60 个样本、前后半段最大值相同、`delta=0`。它证明测试能跑、采集与断言路径完整，不能替代 1800 秒真实长跑，也不作为 30 分钟内存有界的证据。

## 未验证项（不声称通过）

以下项目本轮完全没有执行，仍按[决策 015](../decisions/015-trim-p0.md) 与[派发记录](../dispatch.md)保留为“未验证”，不降低 G2 门槛：

1. **无 GPU / 软件渲染器 / RDP 桌面**：没有在无 3D 加速环境或远程桌面里启动 GPUI 窗口，也没有测量这些环境的空闲 CPU < 2%。
2. **显示环境变化**：睡眠唤醒、显示器热插拔、切换显卡、RDP 断开重连、锁屏后的恢复绘制，均未测试。
3. **完整 30 分钟（1800 秒）真实桌面长跑**：没有在默认 1800 秒下运行 `sustained_30min_memory_soak`，也没有用 `scripts/perf/collect-unix.py --seconds 1800` 跟踪真实 GPUI 窗口和进程树。上文 3 秒结果不是这项证据。
4. **G2 一周人工日常使用**：没有完成一周的本地 shell、SSH、tmux、vim、AI TUI 人工使用；**P5-07 三平台 Tauri 对比**也未开始。本报告的绝对预算自检不能替代它们。

## 运行记录与环境说明

- 09:27 的第一次尝试在步骤 1 的 release 编译阶段失败：当时工作树里另一个并行任务的 `startup_error.rs` 还没补齐（缺 `tests` 模块、`aria_label` 尚未实现），与本卡文件无关。该任务完成后重新运行，10:20、10:21、10:22 三次完整通过；失败时脚本本身按设计以非零退出并标出缺失的证据行。
- 三次测量期间本仓库没有其他 cargo/rustc 进程；同一台机器上另有与本仓库无关的后台任务，因此本报告只记录这三次运行的实测值，不把机器状态当作长期基准。帧 p95 与吞吐的差异已在复跑表中列出。
- 本卡只新增/修改了 `scripts/perf/gpui-p2-25-self-check.mjs` 与本报告；没有改 `scripts/perf/gpui-release-frame-budget.mjs`、`Cargo.toml`、`package.json`、`status.md` 或其他文件。

## 验证命令

| 命令 | 结果 |
| --- | --- |
| `node scripts/perf/gpui-p2-25-self-check.mjs` | PASS, 3 of 3 steps（10:20、10:21、10:22 三次，退出码 0） |
| `pnpm exec prettier --check scripts/perf/gpui-p2-25-self-check.mjs` | 通过 |
| `pnpm exec eslint scripts/perf/gpui-p2-25-self-check.mjs` | 通过（无输出，退出码 0） |
| `pnpm lint && pnpm format:check && pnpm check:size` | 全部通过；`file-size: 2088 files within their limits` |

`pnpm format:check` 与 `pnpm lint` 的作用域是 `src`，因此脚本本身另用上面的 Prettier/ESLint 命令单独核验。