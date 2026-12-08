# P3-13 启动流程、崩溃日志、启动错误窗口与主密码解锁

- 日期：2026-12-08
- 范围：P3-13 启动顺序对齐、旧数据迁移下沉、崩溃日志、独立启动错误窗口、非致命启动告警条、启动期主密码解锁对话框与 SSH/自动隧道延迟门控。
- 平台：macOS arm64 本机自动回归；Windows / Linux 跨平台构建、冷启动时间实测、真实旧版数据目录跨版本升级及物理桌面弹窗交互仍待补，本文不据此签收 P3-13 整卡或 G3。

## 改动摘要

### 1. 旧数据迁移下沉与崩溃日志（`tterm-core` & `src-tauri`）
- [`crates/tterm-core/src/migrate.rs`](../../../crates/tterm-core/src/migrate.rs)：将原 `src-tauri/src/migrate.rs` 中与 Tauri 无关的迁移和 30 天过期清理逻辑下沉为 `migrate_legacy_config_files(data_dir: &Path)` 与 `remove_retired_files(data_dir: &Path)`，保留全部既有单元测试（`retired_file_tests`）。
- [`src-tauri/src/migrate.rs`](../../../src-tauri/src/migrate.rs)：精简为 15 行薄适配层，通过 `crate::app_paths::get(app)?.data_dir` 委托给 `tterm_core::migrate`。
- [`crates/tterm-core/src/crash_log.rs`](../../../crates/tterm-core/src/crash_log.rs)：新增崩溃报告格式化（`format_panic_report`）、写盘（`write_crash_log` 写入 `<log_dir>/crashes/crash-<unix-ms>.log`，仅保留最新 20 份，异常目录返回 `Err` 不二次 panic）与单次链式安装（`install_panic_hook`）。
- [`crates/tterm-core/src/i18n/keys/startup.rs`](../../../crates/tterm-core/src/i18n/keys/startup.rs) 与 `src/i18n/locales/{en.json, zh.json}`：新增 13 个 `startupError.*` 中英翻译键。

### 2. GPUI 启动顺序对齐与可操作启动错误窗口
- [`crates/tterm-gpui/src/terminal_demo/runtime.rs`](../../../crates/tterm-gpui/src/terminal_demo/runtime.rs)：
  - 解析运行路径后立即调用 `install_panic_hook`。
  - 对齐 `src-tauri/src/lib.rs` 启动步骤：`init_config_dir` → `cleanup_stale_pending_update_files` → `backup::remote::clear_downloads` → `db::init` → `migrate_legacy_config_files` → `import_legacy_json_files` → `import_settings_files` → Tokio runtime 与 `build_services` / `secrets.initialize` → `remove_retired_files` → `sftp::internal::api::external::clean_up_on_start`。
  - 新增 `StartupFailureKind`（`ConfigDir` / `Database` / `Runtime` / `SingleInstance`）与 `Startup::Failed(StartupFailure)`，并收集配置回退、旧 JSON 导入失败、`WorkspaceLoad::Unreadable`/`Future` 等非致命启动告警到 `startup_warnings`。
- [`crates/tterm-gpui/src/terminal_demo/window/startup_error.rs`](../../../crates/tterm-gpui/src/terminal_demo/window/startup_error.rs) 与 `startup_error/tests.rs`：
  - 当 `runtime::start` 返回 `Startup::Failed` 或 `Catalogue::embedded()` 失败时打开独立 GPUI 错误窗口（不依赖数据库或完整 `AppServices`，翻译不可用时自动回退英文文案），展示分类说明、原始错误、数据/日志目录及「打开数据目录」「重试」「退出」按钮。
  - 在工作区顶部接入可关闭的启动非致命告警条（挂于 `WindowUi`）。
- [`crates/tterm-gpui/src/terminal_demo/window.rs`](../../../crates/tterm-gpui/src/terminal_demo/window.rs)：将 `impl WindowTab` 移入 `session_workspace.rs`，行数从 794 行降至 774 行。

### 3. 启动主密码解锁对话框与 SSH/自动隧道延迟门控
- [`crates/tterm-gpui/src/startup_unlock/`](../../../crates/tterm-gpui/src/startup_unlock/mod.rs)（`mod.rs`、`state.rs`、`view.rs`、`tests.rs`）：
  - 实现纯函数 `should_prompt_startup_vault_unlock(status, prompt_unlock_on_startup, dismissed)`，对齐 Tauri `useStartupVaultUnlock.ts` 全部真值分支（`migration_pending`、`system` 恢复、`password` 模式开关）。
  - 实现 `StartupUnlockDialog`（支持 `Startup` / `Action` 两种模式、`PasswordInput`、内联错误保留、Enter 提交、Escape/跳过关闭、提交与关闭清空密码）。
- [`crates/tterm-gpui/src/terminal_demo/window/startup_unlock.rs`](../../../crates/tterm-gpui/src/terminal_demo/window/startup_unlock.rs) 与 `startup_unlock/tests.rs`：
  - 窗口首帧不阻塞；窗口建好后在后台线程查询 `secrets.get_status()`。
  - 生产模式（`StartupWorkspace.defer_ssh = true`）下暂缓 `auto_start_tunnels` 与已恢复 SSH 标签拨号，同时本地 Shell 标签照常立即启动；等待中的 SSH 标签保留在原标签位和分屏树中。
  - 状态无需解锁、解锁成功或用户跳过后，立即启动自动隧道并将等待的 SSH 标签原位激活为真实连接会话。
  - 快捷键分发在 `keyboard.rs`（`handle_modal_key`）中优先由解锁弹窗拦截，不泄露给终端窗格。

## 自动化核验记录

- `cargo test -p tterm-core -- migrate crash_log i18n`：35 passed, 0 failed
- `cargo test -p tTerm`：72 passed, 0 failed, 1 ignored（lib）及集成测试 0 failed
- `cargo test -p tterm-gpui startup_error`：15 passed, 0 failed
- `cargo test -p tterm-gpui runtime`：13 passed, 0 failed
- `cargo test -p tterm-gpui startup_unlock`：17 passed, 0 failed
- `cargo test -p tterm-gpui session_workspace`：33 passed, 0 failed
- `cargo clippy -p tterm-core -p tTerm -p tterm-gpui --all-targets -- -D warnings`：0 warnings, 0 errors

## 待补物理桌面与跨平台验证

- 真实旧版本数据目录升级、数据库损坏现场恢复、主密码/系统钥匙串启动解锁、启动期 SSH 与自动隧道延时放行实机验证；
- 真实崩溃后 `crashes/crash-*.log` 落盘与冷启动时间对比；
- Windows / Linux 平台编译与运行复验。
