# GPUI 技术决策与验收

这里保留迁移时的技术约定和未完成的验收项。任务编号、旧版路径和验收状态是当时的记录，不代表当前版本已经通过桌面验收。

- [技术决策](decisions/README.md)、[终端设计](terminal-design.md)、[第三方代码来源](third-party.md)
- [验收标准](acceptance.md)、[功能矩阵](feature-matrix.md)、[设置页清单](settings-inventory.md)
- [界面对比方法](ui-parity.md)、[页面状态](parity/screens.md)
- 迁移前 Windows 性能摘要：[资源](baseline/windows.csv)、[帧间隔](baseline/windows-frames.csv)。当前发布测量见[决策 020](decisions/020-independent-frame-and-throughput-measurements.md)。

旧版行为的回归数据在 `tests/fixtures/tauri/`，设置页截图基准在 `crates/tterm-gpui/tests/fixtures/settings/`。临时截图、原始采样和测试日志请写入 `target/`。
