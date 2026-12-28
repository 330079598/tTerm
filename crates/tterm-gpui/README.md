# tterm-gpui

tTerm 的桌面应用：窗口、标签与分屏、设置页、SFTP 抽屉、日志面板等用户看到和点到的一切。业务逻辑在 `tterm-core`，终端模型与输入编码在 `tterm-terminal` 与 `tterm-terminal-view`，共享组件在 `tterm-ui`。模块划分规则见仓库根的 [AGENTS.md](../../AGENTS.md)。

## 依赖与工具链

- 工具链由仓库根的 `rust-toolchain.toml` 固定。
- `gpui-kit` 由仓库根的 `[workspace.dependencies]` 固定版本，本 crate 不另写版本号。GPUI 与平台层都经它的再导出使用。
- 不启用 `gpui-kit` 的 `gpui-fast` 特性：它是非官方的 GPUI 变体，AGENTS.md 只允许官方来源。`test-support` 只在开发依赖里启用，用来跑无界面测试。
- 不引入 git 依赖。`Cargo.lock` 里 `source = "git+` 的行数为 0。

## 构建

```sh
cargo build -p tterm-gpui
```

Linux 需要 GPUI 的系统依赖。CI 的 apt 行（`.github/workflows/check.yml` 的 `Install dependencies`）安装了：

```text
libfontconfig-dev libfreetype-dev libwayland-dev libxkbcommon-dev libxkbcommon-x11-dev
libx11-dev libxcb1-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev
libvulkan-dev libgl1-mesa-dev libegl1-mesa-dev libdbus-1-dev
```

X11 与 xkbcommon、Wayland 供窗口与键盘使用；fontconfig 与 freetype 供字体度量；Vulkan 与 GL/EGL 是 wgpu 的后端。缺少这些包时，`xkbcommon-sys`、`wayland-sys`、`yeslogic-fontconfig-sys`、`freetype-sys` 之类的 `-sys` crate 会在构建脚本里失败。

Windows 不需要额外的系统依赖；macOS 只需要 Xcode 命令行工具。

## 运行

```sh
cargo run -p tterm-gpui
```

macOS 上 `.cargo/config.toml` 的 runner 会调用 `scripts/macos-dev-bundle.sh`。对 `tterm-gpui`，脚本：

- 生成独立的应用包 `target/debug/bundle/dev-gpui/tTerm GPUI Dev.app`，不共用 Tauri 开发版的 `bundle/dev/tTerm Dev.app`；
- 使用应用标识 `com.stone.tTerm.gpui-dev` 与显示名 `tTerm GPUI Dev`，不读写 `com.stone.tTerm.dev` 中的真实连接数据；
- 不读 `TAURI_CONFIG`，该变量只属于 `tauri dev`；
- 以 `crates/tterm-gpui/resources/Info.plist` 为底生成 `Info.plist`，因此保留 `NSLocalNetworkUsageDescription`；
- 使用 `crates/tterm-gpui/resources/icons/icon.icns` 作为图标。

Windows 与 Linux 直接运行 `target/debug/tterm-gpui`，没有应用包。

## 测试

```sh
cargo test -p tterm-gpui
```

窗口测试用 `gpui-kit/test-support` 的无界面平台，不需要显示服务器。CI 的 `check.yml` 在 Linux、Windows 与 macOS 上运行全部测试。30 会话帧预算与吞吐测量是被 `#[ignore]` 的 release 测试，按 AGENTS.md 的 “Manual performance measurement” 单独运行。
