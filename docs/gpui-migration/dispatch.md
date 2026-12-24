# 迁移脚本用法

```sh
# pi（macOS）
scripts/migration/run-pi.sh <ID> ../tTerm-<ID> <提示词文件> [session]
```

- pi 本身没有沙箱，脚本用 macOS 的 Seatbelt（`sandbox-exec`）包住它：
  - 只允许写 worktree、仓库的 `.git`、cargo/rustup/pnpm 的缓存、pi 自己的状态目录和临时目录；
  - `com.stone.tTerm` 与 `com.stone.tTerm.dev` 的数据目录读写都禁止；
  - 网络、进程、pty 都放行，所以 openpty 一类的测试不用再申请提权。
  - 2026-11-12 实测：写主仓库和桌面被拒绝，读真实数据目录被拒绝，worktree 里的提交、pty、crates.io、cargo 都正常。
- 新会话的 id 是 `<ID>-<时间>`，脚本最后一行会打印出来。返工时把它作为第四个参数续跑，执行者保留上下文。会话文件在派发目录的 `pi-sessions/<ID>/`。
- pi 的 `-p` 模式会读 stdin，stdin 不关就会一直挂着。脚本已经接了 `</dev/null`，手动运行时也要加上。
- 日志 `<ID>-<时间>.jsonl` 是 pi 的事件流，`.last.md` 是从里面取出的最后一条助手消息，`.jsonl.stderr` 是 pi 的告警。
- 提示词里不再需要“沙箱外复跑、申请提权”这几条。

Codex：

```sh
# macOS、Linux
scripts/migration/run-codex.sh <ID> ../tTerm-<ID> <提示词文件> [thread]
# Windows
scripts/migration/run-codex.ps1 -Card <ID> -Worktree ..\tTerm-<ID> -PromptFile <提示词文件> [-ResumeId <thread>]
```

- 日志 `<ID>-<时间>.jsonl` 和最后一条消息 `<ID>-<时间>.last.md` 写在派发目录。派发目录默认是主仓库旁边的 `tTerm-dispatch`，可以用 `TTERM_DISPATCH_DIR` 改。
- 脚本最后一行打印 thread。返工时带上它续跑，执行者会保留上下文。thread 只存在于跑它的那台机器上，换机器后只能开新会话，让执行者先读报告里的评估记录。
- 沙箱用 workspace-write，按需审批，提升权限由自动审查者批准；可写目录是主仓库的 `.git` 和 `~/.cargo`，允许联网。执行者在沙箱里报权限错误时，先看是不是还缺某个可写目录。macOS 上这套配置已在 P0-24 跑过（2026-11-09）。
- 协调者在后台运行脚本，等它结束的通知，不要轮询日志。

## 安全规则

- **真实数据**：`com.stone.tTerm` 与 `com.stone.tTerm.dev` 两个标识的数据目录里是 stone 的真实连接，不得以这两个标识运行 Tauri 版，也不得读写它们的目录。
- **Tauri 版**：按[决策 017](decisions/017-gpui-branch-tauri-untested.md)，`GPUI` 分支上的 Tauri 版不再人工验证，执行者一般不需要运行它。确实要运行时（例如排查自动化测试抓不到的问题），按下面的做法隔离。
- **隔离运行 Tauri**：
  - 用临时标识，写进 `target/` 下的一个 JSON 文件，传给 `--config`。直接在命令行写 JSON 会被 pnpm 弄丢引号。
  - 再把旧版数据的来源指向一个空目录，因为 `src-tauri/src/migrate.rs` 会把旧版目录里的 profiles 与 session 复制进新标识的目录：
    - Windows：设 `APPDATA`，旧版目录是 `%APPDATA%\tterm`。
    - macOS 与 Linux：设 `XDG_CONFIG_HOME`，旧版目录是 `$XDG_CONFIG_HOME/tterm`，否则是 `~/.config/tterm`。
  - 启动后先只读调用 `list_profiles`，确认为空。
  - 用完删除临时标识的数据目录：Windows 在 `%APPDATA%` 与 `%LOCALAPPDATA%` 下，macOS 在 `~/Library/Application Support/` 与 `~/Library/Caches/` 下。
  - 钥匙串按标识区分服务名（`tterm (<标识>)`），临时标识读不到正式版存的密码。
- **真实输入**：允许，但每次输入前确认前台窗口是目标窗口。锁屏时等 stone 解锁。
- **配置**：不修改 Claude Code、Codex 的全局配置和 hooks。
- **提交**：不加 `Co-Authored-By` 或任何 AI 署名。
