<a id="中文"></a>

[English](README.md) · **简体中文**　 |　 [安装](#安装) · [常用快捷键](#常用快捷键) · [更新说明](docs/releases/v1.5.0.md#中文)

<picture>
  <source media="(prefers-reduced-motion: reduce)" srcset="docs/images/tersh-banner.png">
  <img src="docs/images/tersh-banner.gif" width="100%" alt="Tersh 操作演示，依次展示筛选 CSV、批量复制、跟随日志与 SSH 设备拓扑">
</picture>

**Tersh 是一款用键盘操作的终端文件管理器，也能查看 SSH 主机状态。** 排查远端任务时，可以先看哪台机器的 CPU 或内存占用高，再进入它的项目目录，预览结果文件、跟随日志。

[![稳定版](https://img.shields.io/github/v/release/QiushanHuang/Tersh)](https://github.com/QiushanHuang/Tersh/releases/latest)
[![CI](https://github.com/QiushanHuang/Tersh/actions/workflows/ci.yml/badge.svg)](https://github.com/QiushanHuang/Tersh/actions/workflows/ci.yml)
[![许可证](https://img.shields.io/badge/license-MIT-527981)](LICENSE)
[查看静态横幅](docs/images/tersh-banner.png)

## 安装

预编译包支持 **Apple Silicon Mac**，以及 **x86-64 和 ARM64 的 Linux、WSL**。

```sh
curl -fsSL https://raw.githubusercontent.com/QiushanHuang/Tersh/v1.5.0/scripts/install-release.sh -o install-tersh.sh
sh install-tersh.sh
tersh --version
```

[安装脚本](scripts/install-release.sh)自动选择最新稳定版，核验 SHA-256 后安装到已有位置或 PATH 中可写的目录。首次安装时，脚本会为识别出的特定 WSL 转发路径应用[连接设置](docs/wsl-ssh.md)。也可以[手动下载安装包和校验文件](https://github.com/QiushanHuang/Tersh/releases/latest)。macOS 版本未使用 Developer ID 签名，也未经过 Apple 公证。

已安装时，运行 `tersh --check-update` 只检查版本，运行 `tersh --update` 确认并更新。交互模式启动时也会在后台检查，有新版本时在退出前询问是否安装。设置 `TERSH_UPDATE_CHECK=off` 可关闭自动检查。

<details>
<summary>从源码安装，需要 Rust 1.88 或更新版本</summary>

```sh
cargo install --locked --git https://github.com/QiushanHuang/Tersh.git --tag v1.5.0 --bin tersh
tersh --version
```

替换已有的 Cargo 安装时加 `--force`。在本地仓库中可执行 `./scripts/install.sh`。Cargo 安装和手动复制不会自动应用 WSL 连接设置。如有相应转发路径，先运行 `tersh --check-install-patches`，再查看[补丁说明](docs/wsl-ssh.md)。

</details>

## 第一次使用

```sh
tersh                         # 浏览当前目录
tersh ./results               # 从项目目录开始
tersh ./results/run.log       # 直接预览一个文件
tersh --c                     # 查看本机或已配置的 SSH 设备
```

1. **找到文件。** 在文件列表按 `/`，输入部分文件名，按 Enter 保留筛选结果。再按一次 Enter 打开当前项。进入文件预览后，`/` 用于搜索内容。
2. **读懂内容。** 按 `f` 在原文与 CSV、JSON 或 diff 的结构化视图间切换。打开还在写入的日志时，按 `L` 跟随更新，按空格暂停。
3. **找到操作。** 回到文件列表，按 `o` 输入“复制 路径”，选择复制相对路径或绝对路径。按 `?` 可查看当前快捷键。

![两个文件已标记，中间预览 CSV，右侧可以核对所选项目](docs/images/workbench/workbench-survey.png)

### 批量复制，核对结果

用空格标记文件，按 `yy` 复制，进入目标目录后按 `p` 粘贴。有标记时，移动光标不会改变本批操作对象。没有标记时，操作针对光标所在行。

一次处理至少 64 个顶层项目时，底部先显示目标目录和检查进度。此时按 Esc 可取消，不会开始写入。传输开始后按 Ctrl+X 请求停止，已完成的项目会保留。按 `J` 查看失败项、重试未完成的部分或导出结果。如果文件在列表加载后发生了变化，按 `r` 刷新并重新核对选择。

![批量复制开始前，保留源文件列表，同时显示检查数量、目标路径和取消键](docs/images/workbench/checking-copy.png)

### 从设备状态进入项目目录

没有配置清单时，`tersh --c` 可以直接查看本机。要添加设备，复制[清单示例](examples/servers.json)，填入自己的主机和跳板信息，保存到 `~/.config/tersh/servers.json`。运行 `tersh --c --list-hosts` 就能检查设备别名、本机身份和跳板路径，不会发起探测。

![SSH 设备拓扑、资源占用以及历史趋势](docs/images/cluster-topology.png)

按 `/` 找设备，`H` 查看 CPU、内存和 GPU，`s` 打开终端会话，`t` 进入该设备的文件工作台。主机探测沿用已有 SSH 凭据和已信任的主机密钥。使用 `t` 前要先在远端安装 Tersh。文件操作在当前工作台所在的机器上执行，复制缓冲区仅在当前会话内有效。

[多设备部署与跳板](docs/shared-fleet.md#中文) · [硬件指标](docs/hardware-manager.md) · [刷新和过期数据](docs/configuration.md#host-attention-and-refresh)

## 常用快捷键

| 场景 | 默认操作 |
| --- | --- |
| 文件列表 | `j` / `k` 或方向键移动 · Enter 打开 · `h` 返回上级 · `.` 显示隐藏项 · `r` 刷新 |
| 选择 | 空格标记 · `a` 全选可见项 · Esc 先清标记，再清筛选 |
| 文件操作 | `yy` 复制 · `x` 剪切 · `p` 粘贴 · `c` 复制到 · `m` 移动到 · `n` 重命名 · `e` 编辑 |
| 路径与地点 | `yf` 复制文件名 · `yr` 相对路径 · `ya` 绝对路径 · `b` 地点 · `B` 固定或取消固定 |
| 预览与日志 | `/` 搜索 · `n` / `N` 下一个或上一个匹配 · `L` 跟随日志 · 空格暂停或继续跟随 |
| 任务 | `J` 进度与最近结果 · `[` / `]` 切换记录 · `r` 重试 · `e` 导出 |
| 设备页 | `1` / `2` / `3` 切换布局 · `m` 拓扑 · `P` 暂停探测 · `a` 需关注的设备 · `E` 事件 |
| 帮助与退出 | `o` 操作菜单 · `?` 快捷键 · Esc 或 Ctrl+G 取消 · `q` 返回或退出 |

**误删后如何恢复？** 用 `d` 移入回收站的项目，可以重新从原工作目录启动 Tersh，按 `u` 查看并恢复。原位置有同名文件时不会覆盖。大写 `D` 需要输入确认词，执行后无法恢复。最近 20 条任务摘要只保留在当前会话中。[文件操作与恢复规则](docs/configuration.md#file-operation-boundaries)

## 适配当前终端

```sh
tersh --ui-profile mobile --theme contrast
tersh --ui-profile ssh
tersh --ui-profile desktop --no-motion
tersh --dump-keymap > keymap.json
tersh --keymap keymap.json
```

窄屏优先显示文件名。达到 80 列时显示预览，达到 120 列时可用 `I` 切换检查栏。SSH 预设使用 ASCII 并关闭动画。设置 `NO_COLOR=1` 可关闭颜色。菜单和底部提示会跟随[自定义键位](examples/keymap.json)更新。

[配置手册](docs/configuration.md) · [终端选目录](scripts/tersh-cd.sh) · [版本记录](CHANGELOG.md) · [设计依据与性能实测](docs/workbench-optimization.md) · [贡献指南](CONTRIBUTING.md) · [MIT 许可证](LICENSE)
