# GUI 框架原型

阶段 1 用来给 gpui、iced、egui 做同样的事、测同样的数。结论和数据对比在 [`docs/native/TOOLKIT.md`](../docs/native/TOOLKIT.md)。选定框架后这个目录就完成使命了，可以整个删掉。

## 目录

| 目录 | 内容 |
|---|---|
| `common/` | 三个原型共用的东西：5000 条消息的语料、流式输出模拟、脚本化的滚动和画布运动、终端后端（PTY 加 `alacritty_terminal`）、帧时间统计和报告格式 |
| `gpui/` | gpui 原型，依赖 `gpui-kit` 0.7.1 |
| `iced/` | iced 0.14 原型 |
| `egui/` | egui 0.36 原型 |
| `harness/harness.py` | 测量脚本：启动原型、挪窗口、截图、数协议调用、汇总 |
| `results/<框架>/` | 每个候选的 `summary.json` 和截图 |

每个原型是独立的包，各有自己的 `Cargo.lock`，共用 `spikes/target/`。

## 构建

```bash
export CARGO_HOME=/data/Project/codeg/.native-work/cargo-home
cd spikes/gpui && cargo build --release    # iced、egui 同理
```

需要 `clang` 和 `mold`（`.cargo/config.toml` 里指定的链接器）。

## 运行

三个原型接受同一套参数：

```bash
spikes/target/release/spike-gpui                      # 对话屏，可以手动操作
spikes/target/release/spike-gpui --screen term        # chat | markdown | term | code | canvas | overlay
spikes/target/release/spike-gpui --bench scroll --report /tmp/scroll.json
```

`--bench` 可选 `startup`、`idle`、`scroll`、`stream`、`scrollstream`、`canvas`、`frames`，跑完自己退出并写出报告。其余参数见 `common/src/cli.rs`。

## 测量

```bash
python3 spikes/harness/harness.py gpui all            # 全部检查，约 6 分钟，会反复弹窗
python3 spikes/harness/harness.py iced scroll idle    # 只跑指定的几项
```

需要 `kdotool`、`spectacle`、`wl-copy`。测量期间不要在机器上跑别的重负载。

## 界面自动化测试

每个原型里有一条不需要显示服务器的界面测试（往输入框打字、点发送、断言多了一条消息）：

```bash
cd spikes/gpui && cargo test
```
