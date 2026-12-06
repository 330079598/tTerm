# 标签重命名/复制/移动与关闭保护、连接分组设置页（12/14）与关于对话框实施与验收记录

- 日期：2026-12-06
- 分支：`GPUI`
- 提交：`6f75bad7`、`5b782cb5`、`c85d6425`、`10030b96`、`dd998431`
- 结论：**转为进行中**（Windows 本机自动化、前端 6 项检查、`cargo fmt`、全工作区严格 Clippy、文件大小与 release 性能门禁全部通过；物理桌面跨平台操作、系统拖拽手感、真实远程 SSH 编辑/传输关闭确认与整页视觉对照待补，不据此签收整卡或 G2/G3）。
- 说明：关于对话框按用户确认**跳过第三方许可（Third-Party Licenses）**，暂不实现许可列表与依赖许可生成。

## 1. 共享核心键与 UI 基础层（`6f75bad7`）

- `crates/tterm-core/src/i18n/keys/`：
  - `keys/window.rs`：补齐 18 个标签重命名、上下文菜单动作、移出窗格、分屏关闭确认与活跃传输关闭保护键。
  - `keys/profile_groups.rs`：新增 38 个连接分组与批量管理键。
  - `keys/about.rs`：新增 22 个关于对话框与通用设置维护区键（刻意不含 `about.licenses`）。
  - `keys.rs` 精简注释保持在 792 行，并全部接入 `i18n/tests.rs` 双语完整性检查（20 项 i18n 测试全过）。
- `crates/tterm-ui/`：新增 6 枚 Lucide/品牌 SVG 图标（`arrow-up-right`、`check-check`、`plug-zap`、`usb`、`wrench`、`github`）并扩展 `MenuIcon::{Edit, Duplicate, MoveOut}`（105 项 `tterm-ui` 测试全过）。

## 2. 关于对话框与通用设置维护区（`5b782cb5`、`dd998431`）

- `crates/tterm-gpui/src/about_dialog/`（7 项单元测试）：
  - 窗口级可复用 `AboutDialog` 实体，展示缓存 PNG 图标（`128x128.png`）、标题、副标题、运行时版本号、13 个开源项目双栏致谢网格（点击通过 `OpenTargets::open_url` 打开并带内联失败提示）及页脚 GitHub 按钮；不渲染第三方许可按钮或视图。
  - Escape / 点击遮罩 / 关闭按钮均正确关闭并恢复原焦点；支持主题与中英语言切换热更新。
- `crates/tterm-gpui/src/general_setting/maintenance.rs`（8 项新增测试，26 项 `general_setting` 测试全过）：
  - 通用设置页底部新增「维护」区块（清除会话数据 + 关于 tTerm）。
  - 清除会话数据弹出破坏性确认框，确认后调用 `tterm_core::session_restore::clear_session_service()` 并触发进程重启（忙碌态禁用重复提交并阻止离开设置页）。
- 窗口与搜索联动（`dd998431`）：接入 `settings.maintenance`、`settings.clearSession`、`settings.about` 3 条设置搜索索引、Escape 层级（先关确认框再关设置）、`Prototype` 窗口级 `AboutDialog` 挂载与 macOS 原生应用菜单「About tTerm」。

## 3. 连接分组设置页（12/14，`c85d6425`、`dd998431`）

- `crates/tterm-gpui/src/profile_groups_setting/`（30 项模块测试）：
  - `ProfileGroupsBackend` 抽象与 `LiveProfileGroupsBackend` 复用 `tterm_core::profiles::group_service` / `service`、`tunnel::manager::list_tunnels_service` 及 `app_state` 折叠状态持久化。
  - 完整实现顶层新建分组（Enter 提交、`/` 与同级重名校验）、搜索与「全选匹配项」及空搜索态、批量选中栏（自动修剪离开过滤集的勾选 + 批量删除与隧道占用警告）、递归分组树与未分组卡片、展开/折叠持久化与搜索期临时折叠恢复、行内新建子组与行内重命名、未过滤直属连接计数删除确认（顶层/嵌套文案区分）、连接行（复选框/类型徽标/副标题/连接/编辑/删除含隧道警告）及 GPUI `.on_drag`/`.on_drop`（单选与多选连接跨组/排序、分组跨父级与 `RootDropZone` 移至顶层、循环与同级重名拦截）。
- `settings_page/` 接入（设置页推进至 **12/14**，151+ 项 `settings_page` 测试通过）：
  - `SettingsTab::ProfileGroups` 置于侧栏 Workspace 首位，接入搜索索引；拆出 `settings_page/results.rs` 使 `settings_page/mod.rs` 降至 652 行。
  - Wave 3（`dd998431`）将 `ProfileGroupsEvent::{ConnectProfile, EditProfile, Toast}` 经 `SettingsPage` 路由至 `Prototype`（直连已保存 SSH 配置、关闭设置并打开编辑弹窗、推送 Toast）。

## 4. 标签重命名/复制/移动/重新打开与完整关闭保护（`10030b96`、`dd998431`）

- **每标签查询能力**：新增 `TransferStore::active_count_for_tabs`（按顶层活跃传输计数避免批次重复）与 `SftpDrawerController::unsaved_remote_edit_count_for_tabs` / `unsaved_remote_edit_filenames`。
- **标签重命名（`window/tab_rename.rs`）**：修正自定义标题优先级（用户重命名优先于 PTY OSC 标题并同步窗口标题）；接入 `TabsRenameActive`（`mod+shift+r`）与右键菜单入口、模态重命名对话框及仅本地已重命名标签可见的「使用自动名称」还原按钮。
- **复制标签（`window/tab_duplicate.rs`）**：复用 `tterm_core::workspace::tabs_state::get_duplicate_tab_title`（`web` → `web-2` → `web-3`），支持本地 Shell（保留工作目录）、已保存 SSH 与快速连接克隆，不继承 `agentResume` 与恢复态；接入 `TabsDuplicateActive`（`mod+shift+d`）与右键菜单。
- **移动窗格到新标签**：`SplitState::break_out` 复用 `tterm_core::workspace::tab_groups::break_out_pane`，保留存活会话不重启，单窗格时轻推提示；接入 `WorkspaceMovePaneToNewTab` 与分屏右键菜单。
- **重新打开关闭标签（`window/tab_reopen.rs`）**：复用 `tterm_core::workspace::tabs_state::reopen`（上限 20 条 LIFO、自动剥离密码/口令），`SplitState::place_reopened` 还原整张分屏卡结构或单窗格至锚点旁；接入 `TabsReopenClosed`（空栈透传按键）与全标签右键菜单（含 `chord_for` 快捷键显示）。
- **关闭保护（`window/tab_close_guard.rs`、`background/dialog.rs`、`background.rs`）**：
  - 全部标签/窗格关闭入口经 `request_close_panes` 按严格顺序检查：分屏整卡关闭确认（≥2 窗格）→ 未保存内置远程文件编辑确认 → 活跃传输确认；任一步取消即中止并恢复焦点。
  - `CloseRequestDialog` 在存在活跃隧道时展示运行中隧道数提示；应用退出守卫 `background_context` 同步纳入 SFTP 抽屉中未保存的内置远程编辑文件。
- 26 项 `tab_lifecycle_tests`、`split_state`、`tab_context_menu` 与 `background` 测试全部通过，`window.rs` 保持 794 行。

## 5. 最终全工作区验证（`dd998431`）

- 前端 6 项 `pnpm` 门禁：`lint`、`format:check`、`check:tokens`、`typecheck`、`test`（1368 Vitest + 47 脚本测试，含 8/8 IPC 签名检查）、`check:size`（2001 文件）全绿。
- Rust：`cargo fmt --all --check`、`cargo clippy --workspace --all-targets -- -D warnings` 全绿；测试：`tterm-core` 2144、`tterm-terminal` 417、`tterm-terminal-view` 262、`tterm-ui` 105、`tterm-platform` 33、`tTerm` 74、`tterm-gpui` 1756（另含 11 项集成/示例测试）全过（仅跳过 Windows 本机 ConPTY 既有环境用例 `input_and_ctrl_c_bypass_a_saturated_output_parser`）。
- Release 独立门禁（Windows x64）：前台加载 p95 = **322.2 µs**（上限 16.667 ms；基线 p50 = 168.5 µs / p95 = 228.9 µs，30 后台 p50 = 198.1 µs / p95 = 322.2 µs，采样窗确认 6,084,400 B / 228.05 MiB/s），后台 30 会话 30 MiB = **137.412 ms / 218.32 MiB/s**（上限 500 ms，底线 60 MiB/s）。
- **待补**：跨平台物理桌面拖拽手感、真实远程 SSH 编辑/传输场景下的关闭保护复验、macOS 原生菜单实机核验、双端配置互写与整页视觉对照。
