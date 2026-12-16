# P5-02 GPUI 三平台打包与 Release Preflight 收口记录

- 日期：2026-12-16
- 分支：`GPUI`
- 结论：**P5-02 进行中（配置与本地预检完成，跨平台实机/CI 待补）**。本轮补齐了 GPUI 三平台打包脚本、共享打包配置、release preflight/dry-run、完整六 artifact 与签名校验以及手动隔离 release workflow；当前只在 macOS 本机完成 Node 测试、格式/语法、静态 preflight 与 RPM dry-run。GitHub Actions 实跑、Windows NSIS/makensis 安装覆盖升级卸载、Ubuntu 24.04 上真实 RPM、macOS arm64/x64 的 `cargo-packager` 构建、Apple 签名/公证、真实发布与升级演练均未验证，因此不签收 P5-02，也不把功能矩阵打包项记为“对齐”。
- 范围：本轮文档收口只修改 `docs/gpui-migration/status.md`、`docs/gpui-migration/feature-matrix.md` 并新增本报告；未修改任何代码、脚本或 workflow。P5-03 保持进行中，P5-05 与后续 P5-06/P5-07 不提前改变。

## 1. 改动文件

### 本轮工作树中的打包实现与测试

| 文件                                           | 状态 | 内容                                                                                                                                                                                                                                                                                        |
| ---------------------------------------------- | ---- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `.github/workflows/release-gpui.yml`           | 修改 | 手动 `workflow_dispatch` 的隔离 GPUI release 流程：测试与版本解析、全量 preflight（`dry_run=true` 也执行）、签名输入校验、RPM dry-run、四目标矩阵构建打包、逐平台产物与签名校验、仅在非 dry-run 时发布隔离 prerelease，以及只写 `github-pages` 的 `update/gpui-beta/latest.json` 更新清单。 |
| `scripts/packaging/gpui/build-macos.sh`        | 修改 | macOS arm64/x64 构建与打包入口：生成共享配置与第三方声明、`--dry-run`/`--preflight`/`--require-signing`、检查 `Info.plist` 与产物、完整性校验公证凭据、`notarytool`/`stapler` 步骤、生成 `.app.tar.gz` 并签名。                                                                             |
| `scripts/packaging/gpui/build-linux.sh`        | 修改 | Linux x86_64 构建与打包入口：AppImage 与 deb 继续由 `cargo-packager` 生成并重命名为 updater 约定名称；RPM 改由 `rpm.mjs` + 系统 `rpmbuild` 生成；支持 `--dry-run`、`--preflight`、`--skip-rpm`、`--rpm-release`、`--require-signing` 与三产物签名。                                         |
| `scripts/packaging/gpui/build-windows.ps1`     | 修改 | Windows x86_64 NSIS 构建入口：生成并校验 `cargo-packager 0.11.8` 配置（拒绝 `installerHooks`、要求存在的自定义模板与 hook 定义）、暂存 ConPTY/许可证/第三方声明、支持 `-DryRun`/`-Preflight`/`-RequireSigning`、构建并签名安装包。                                                          |
| `scripts/packaging/gpui/packager-config.mjs`   | 修改 | 统一生产与 `gpui-dev` 身份、四目标 triple、产物命名、macOS `Info.plist` 与签名身份、Windows 资源与自定义 NSIS 模板/`preinstallSection` hook 定义、Linux deb/RPM 依赖与 RPM 版本拆分/Epoch 元数据。                                                                                          |
| `scripts/packaging/gpui/preflight.mjs`         | 新增 | release contract preflight、打包输入 preflight、单平台产物校验、完整六 updater artifact + 签名 + 两个 DMG 校验、release asset 列表校验，并检查所有目标配置、资源和脚本约束。                                                                                                                |
| `scripts/packaging/gpui/rpm.mjs`               | 新增 | 渲染 RPM spec/desktop entry，计算安装路径、依赖、Epoch、Release 与预期文件名；提供 dry-run、preflight 和调用系统 `rpmbuild` 的正式构建。                                                                                                                                                    |
| `scripts/packaging/gpui/windows/installer.nsi` | 新增 | 基于 `cargo-packager 0.11.8` 模板的自定义 NSIS 安装器，真实包含 `hooks.nsh` 并调用 `NSIS_HOOK_POSTINSTALL` / `NSIS_HOOK_PREUNINSTALL`，处理 `$UpdateMode`、快捷方式、AppUserModelID、系统集成与用户数据保留。                                                                               |
| `scripts/packaging/gpui/README.md`             | 修改 | 记录三平台脚本用法、固定 `cargo-packager 0.11.8`、RPM dry-run/preflight、第三方声明、签名/公证、Linux 依赖、Windows 安装检查清单与手动 release 流程。                                                                                                                                       |
| `scripts/migration/gpui-packaging.test.mjs`    | 修改 | 打包脚本与流程回归测试：身份/命名/配置、Windows NSIS 模板与 hooks、RPM spec/plan/dry-run/preflight、三平台 preflight/dry-run、六 artifact 与 updater manifest 契约、release workflow 隔离性及第三方声明工具测试。                                                                           |

本轮流程直接使用、但不在当前工作树差异中的基础文件：`scripts/packaging/gpui/windows/hooks.nsh`（参数化安装/卸载钩子）与 `scripts/packaging/gpui/gen-third-party-notices.mjs`（第三方许可声明生成器）。

### 本轮文档收口文件

- `docs/gpui-migration/status.md`：新增 2026-12-16 P5-02 进展条目，更新任务表中的 P5-02 与 P4-27 统计，保持 P5-03 进行中以及 P5-05/P5-06/P5-07 不变。
- `docs/gpui-migration/feature-matrix.md`：将“打包、签名与更新发布”改为“进行中（配置与本地预检完成，跨平台实机/CI 待补）”，同步覆盖统计与主要缺口，并更新第三方声明随包说明。
- `docs/gpui-migration/reports/P5-02-gpui-packaging.md`：本报告。

## 2. 当前实现要点

- **Windows**：使用 `cargo-packager 0.11.8` 自定义 NSIS 模板 `windows/installer.nsi`，通过 `preinstallSection` 注入 `PRODUCT_NAME`、`APP_IDENTIFIER`、`MAIN_BINARY_NAME`、`MANUFACTURER`、`CLI_COMMAND_NAME`、`MENU_VERB_KEY`、`ENABLE_SYSTEM_INTEGRATION` 与 `hooks.nsh` 所在 include 目录，绕开 0.11.8 不支持的 `installerHooks` 字段；模板包含 `hooks.nsh` 并真实调用安装后/卸载前宏。安装后合并开始菜单布局、修复 AppUserModelID 并恢复系统集成；真实卸载清理快捷方式、安装位置注册表与系统集成，`$UpdateMode=1` 时保留这些内容，且不删除 `%APPDATA%` 用户数据。安装包随带 `conpty.dll`、`OpenConsole.exe`、`conpty-LICENSE.txt` 与 `THIRD-PARTY-NOTICES.txt`。
- **Linux**：AppImage 与 deb 继续使用 `cargo-packager`，并声明 Ubuntu 24.04 下 GPUI 所需字体、Wayland/X11、Vulkan/GL/EGL 与 D-Bus 运行库；RPM 不使用 `cargo-packager`，改由 `rpm.mjs` 渲染 spec 并调用系统 `rpmbuild`。RPM 将 `0.8.3-beta.1` 拆为 `Version: 0.8.3` 与 `Release: beta.1`，保留 Epoch 1，并安装主程序、第三方声明、desktop entry 与 hicolor 图标。
- **macOS**：脚本按 `aarch64`/`x86_64` 生成 `.app`、`.dmg` 与 updater 使用的 `.app.tar.gz`，随包附 `THIRD-PARTY-NOTICES.txt`，要求 `Info.plist` 存在 `NSLocalNetworkUsageDescription`；支持 `APPLE_SIGNING_IDENTITY`，公证凭据完整时先公证并 staple `.app`/DMG 再生成 `.app.tar.gz`，凭据不完整时明确失败。
- **预检与工作流**：`preflight.mjs` 校验四个目标、六件 updater artifact（macOS arm64/x64 `.app.tar.gz`、Windows NSIS、Linux AppImage/deb/RPM）、对应 `.sig` 与两个 macOS DMG，并可校验单平台目录与 GitHub release asset 列表；脚本还提供 `--dry-run`、`--preflight` 与 `--require-signing`。release workflow 仅手动触发，`dry_run=true` 不发布；真实发布使用隔离 prerelease，`gpui-beta` 清单只写 `update/gpui-beta/latest.json`，不触碰 Tauri 的 `stable`/`beta-dev`。

## 3. 验收命令与结果（macOS 本机）

| 命令                                                                                                                                                                                                                                                                   | 结果                                                                                                                          |
| ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------- |
| `node --test scripts/migration/gpui-packaging.test.mjs .github/scripts/build-updater-manifest.test.mjs`                                                                                                                                                                | 通过：44 项测试全部通过、0 失败（打包脚本 38 项 + updater manifest 6 项）。                                                   |
| `node --check scripts/packaging/gpui/packager-config.mjs && node --check scripts/packaging/gpui/preflight.mjs && node --check scripts/packaging/gpui/rpm.mjs && node --check scripts/packaging/gpui/gen-third-party-notices.mjs`                                       | 通过：Node 语法检查无错误。                                                                                                   |
| `bash -n scripts/packaging/gpui/build-linux.sh && bash -n scripts/packaging/gpui/build-macos.sh`                                                                                                                                                                       | 通过：bash 语法检查无错误。                                                                                                   |
| `pnpm exec prettier --check scripts/packaging/gpui/packager-config.mjs scripts/packaging/gpui/preflight.mjs scripts/packaging/gpui/rpm.mjs scripts/migration/gpui-packaging.test.mjs .github/workflows/release-gpui.yml`                                               | 通过：Prettier 检查全部匹配。                                                                                                 |
| `pnpm format:check`                                                                                                                                                                                                                                                    | 通过：仓库 `src` Prettier 检查通过。                                                                                          |
| `node scripts/packaging/gpui/preflight.mjs --version 0.8.3 --channel production`                                                                                                                                                                                       | 通过：`GPUI release preflight passed for 0.8.3 (production): 4 targets, 6 updater artifacts with signatures.`                 |
| `./scripts/packaging/gpui/build-linux.sh --dry-run --arch x86_64 --version 0.8.3-beta.1 --channel production`                                                                                                                                                          | 通过：输出 `rpmbuild` 计划，RPM `version: 0.8.3`、`release: beta.1`、`epoch: 1`，预期产物为 `tTerm-0.8.3-beta.1.x86_64.rpm`。 |
| `node scripts/packaging/gpui/rpm.mjs --version 0.8.3-beta.1 --channel production --arch x86_64 --stage-dir target/gpui-packaging/linux-x86_64/stage --out-dir target/gpui-packaging/linux-x86_64/out --work-dir target/gpui-packaging/linux-x86_64/rpmbuild --dry-run` | 通过：无需 `rpmbuild` 或已暂存输入即可生成 spec/desktop 并输出计划 JSON。                                                     |

## 4. 已知限制与尚未验证项

- 未实际触发或运行 GitHub Actions 的 `prepare`、`preflight`、`package`、`publish` 与 `publish-gpui-manifest` jobs，workflow 表达式、runner 工具安装与 artifact 传递仅有静态/Node 测试覆盖。
- Windows 未运行 NSIS/makensis 真实构建，也未验证安装、覆盖安装现有 Tauri 版、`/UPDATE` 升级、卸载清理、快捷方式/AppUserModelID、系统集成钩子与 ConPTY 从安装目录加载。
- Ubuntu 24.04 未运行真实 `rpmbuild` 生成 RPM，未验证 RPM 的安装、升级、卸载、依赖解析与 desktop/图标/声明文件落盘；AppImage 与 deb 也尚未在真实 Linux 环境生成并安装验证。
- macOS arm64 与 x64 均未通过 `cargo-packager` 真实构建 `.app`、`.dmg`、`.app.tar.gz`，未核对包内 `Info.plist`、第三方声明、应用签名与 updater 压缩包内容。
- Apple 代码签名与公证（`notarytool`/`stapler`）未用真实证书与账号验证；更新签名未用真实 minisign 私钥执行完整签名与校验链路。
- 未执行真实发布（GitHub prerelease、`github-pages` 上的 `update/gpui-beta/latest.json`）与真实升级演练（Tauri 版 → GPUI 版及后续 GPUI 升级）。
- `scripts/packaging/gpui/README.md` 中旧的 `cargo-packager 0.11.8 caveat` 段落仍描述“未接入前需移除 installerHooks/自定义模板”，与当前 `installer.nsi` + `preinstallSection` 的真实接入不一致；本轮按“只改指定文档”的约束未修改脚本文档，留待后续同步清理。

## 5. 后续验收顺序

1. 在 GitHub Actions 手动触发 `release-gpui.yml` 且 `dry_run=true`，验证 `prepare` 测试与版本解析、`preflight`（含签名输入校验与 RPM dry-run）、四目标矩阵构建、逐平台产物/签名校验与 artifact 上传，不产生发布。
2. 在干净 Windows 环境验证 NSIS/makensis 构建与签名，执行 Tauri 生产版覆盖安装、`/UPDATE` 升级与卸载：确认单一根开始菜单快捷方式、AppUserModelID 一致、ConPTY 从安装目录加载、系统集成恢复/清理、用户数据保留及注册表清理范围。
3. 在 Ubuntu 24.04 运行 Linux 打包脚本，验证真实 `rpmbuild` 产出、RPM 元数据与依赖、安装/升级/卸载，并核对 AppImage、deb 与 RPM 三件产物及签名。
4. 在 macOS（arm64 与 x64）分别运行真实 `cargo-packager` 构建，核对 `.app`/`.dmg`/`.app.tar.gz`、`Info.plist` 局域网说明与第三方声明；配置真实 `APPLE_SIGNING_IDENTITY` 与公证凭据完成签名、公证和 staple。
5. 用真实签名密钥执行 `dry_run=false`，验证隔离 prerelease 资产、完整六 artifact/签名校验以及仅 `gpui-beta` 更新 `update/gpui-beta/latest.json`。
6. 结合 P5-03/P5-04 执行 Tauri 版 → GPUI 版 → 新 GPUI 版的升级、回退与数据完整性演练；以上全部完成并有可复现证据后，才把 P5-02 标为“通过”并把功能矩阵打包项升为“对齐”。
