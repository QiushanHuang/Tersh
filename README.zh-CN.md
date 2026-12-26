<a name="top"></a><a name="tersh"></a>
<p align="center">
  <a href="README.md#english"><img src="docs/brand/badges/lang-en.svg" height="34" alt="English"></a>
  <a href="README.md#中文"><img src="docs/brand/badges/lang-zh.svg" height="34" alt="简体中文"></a>
</p>

<picture>
  <source media="(prefers-reduced-motion: reduce)" srcset="docs/images/tersh-banner.png">
  <img src="docs/images/tersh-banner.gif" width="100%" alt="Tersh 演示，依次展示 CSV 筛选、批量复制、跟随日志和 SSH 设备页">
</picture>

<p align="center">
  <a href="https://github.com/QiushanHuang/Tersh/releases/latest"><img alt="最新稳定版" src="https://img.shields.io/github/v/release/QiushanHuang/Tersh"></a>
  <a href="https://github.com/QiushanHuang/Tersh/actions/workflows/ci.yml"><img alt="构建与测试" src="https://github.com/QiushanHuang/Tersh/actions/workflows/ci.yml/badge.svg"></a>
  <a href="LICENSE"><img alt="MIT 许可" src="https://img.shields.io/badge/license-MIT-527981"></a>
  <a href="docs/images/tersh-banner.png"><img alt="静态横幅" src="https://img.shields.io/badge/preview-static-52677c"></a>
</p>

<a name="简体中文"></a>

## 中文

**Tersh 是一款终端文件管理器，也能查看 SSH 主机状态。** 先找到运行任务的机器，再进入项目目录查看结果、跟随日志。本机和远端工作台使用同一套快捷键。

<p align="center">
  <a href="#安装" title="安装"><img src="docs/brand/badges/install-zh.svg" height="28" alt="安装"></a>
  <a href="#快速开始" title="快速开始"><img src="docs/brand/badges/start-zh.svg" height="28" alt="上手"></a>
  <a href="#文件与日志" title="文件与日志"><img src="docs/brand/badges/files-zh.svg" height="28" alt="文件"></a>
  <a href="#任务与恢复" title="任务与恢复"><img src="docs/brand/badges/jobs-zh.svg" height="28" alt="任务"></a>
  <a href="#ssh-设备页" title="SSH 设备页"><img src="docs/brand/badges/ssh-zh.svg" height="28" alt="SSH"></a>
  <a href="#常用快捷键" title="常用快捷键"><img src="docs/brand/badges/keys-zh.svg" height="28" alt="快捷键"></a>
  <a href="#终端设置" title="终端设置"><img src="docs/brand/badges/settings-zh.svg" height="28" alt="设置"></a>
  <a href="#更新说明" title="更新说明"><img src="docs/brand/badges/updates-zh.svg" height="28" alt="更新"></a>
</p>

### 安装

预编译包支持 **Apple Silicon Mac**，以及 **x86-64 和 ARM64 架构的 Linux 与 WSL**。

```sh
tersh_src=https://raw.githubusercontent.com/QiushanHuang/Tersh
curl -fsSL -o install-tersh.sh \
  "$tersh_src/v1.5.0/scripts/install-release.sh" &&
  sh install-tersh.sh && tersh --version
```

安装脚本会选择最新稳定版并核验 SHA-256。首次安装时，如果识别到特定的 WSL 转发路径，脚本还会应用相应的连接设置。

已经装过 Tersh？运行 `tersh --check-update` 只检查版本，运行 `tersh --update` 确认后升级。

<p align="left">
  <a href="https://github.com/QiushanHuang/Tersh/releases/latest"><img src="docs/brand/badges/download-zh.svg" height="26" alt="下载正式版"></a>
  <a href="scripts/install-release.sh"><img src="docs/brand/badges/script-zh.svg" height="26" alt="安装脚本"></a>
  <a href="docs/wsl-ssh.md"><img src="docs/brand/badges/wsl-zh.svg" height="26" alt="WSL 说明"></a>
</p>

<details>
<summary>从源码安装或指定安装目录</summary>

使用 Rust 1.88 或更新版本执行以下命令。

```sh
cargo install --locked \
  --git https://github.com/QiushanHuang/Tersh.git \
  --tag v1.5.0 --bin tersh
```

替换已有的 Cargo 安装时加 `--force`。在本地仓库中可直接运行 `./scripts/install.sh`。发行版安装脚本会优先使用已有位置或 PATH 中可写的目录，也可以用 `TERSH_INSTALL_DIR` 指定位置。

Cargo 安装和手动复制不会自动应用 WSL 连接设置。如需使用这类转发，先运行 `tersh --check-install-patches`，再决定是否应用补丁。

</details>

<a name="第一次使用"></a>

### 快速开始

```sh
tersh                       # 浏览当前目录
tersh ./results             # 从项目目录开始
tersh ./results/run.log     # 直接预览文件
tersh --c                   # 打开设备页
```

**试着打开一份表格。** 在有数据文件的目录按 <kbd>/</kbd>，输入 `csv`，按 <kbd>Enter</kbd> 保留匹配结果。用方向键选择文件，再按一次 <kbd>Enter</kbd> 打开，按 <kbd>f</kbd> 查看分列后的内容。

按 <kbd>o</kbd> 打开操作菜单，输入“复制 路径”，就能选择复制相对路径或绝对路径。在文件列表中按 <kbd>?</kbd> 可以查看当前快捷键。

<p align="right">
  <a href="#中文" title="中文目录"><img src="docs/brand/badges/menu-zh.svg" height="26" alt="目录"></a>
  <a href="README.md#quick-start" title="Read in English"><img src="docs/brand/badges/lang-en.svg" height="26" alt="English"></a>
</p>

<a name="地点日志与最近结果"></a>

### 文件与日志

![文件列表里标记了两份文件，中间预览 CSV，右侧检查栏列出选中的文件](docs/images/workbench/workbench-survey.png)

- **筛选文件。** 按 `/` 在已加载的目录中查找。编辑时按 Esc 恢复原来的筛选条件。如果磁盘上的文件有变化，按 `r` 刷新。
- **阅读内容。** 在预览中按 `/` 搜索正文，按 `n` 或 `N` 跳到下一处或上一处。按 `f` 可在原文与 CSV、JSON 或 diff 的结构化视图之间切换。
- **跟随日志。** 选中日志后按 `L`，空格暂停或继续跟随。搜索或滚动时会自动暂停，方便留在当前行阅读。
- **返回常用目录。** 按 `B` 固定当前目录，按 `b` 搜索已固定和最近访问的地点。

<a name="批量复制核对结果"></a><a name="后台任务与恢复"></a>

### 任务与恢复

1. **选文件。** 用空格标记文件，再按 `yy` 复制。没有标记时，操作针对光标所在行。
2. **选目标。** 打开目标目录，按 `p` 粘贴。一次处理至少 64 个顶层项目时，Tersh 会在后台检查目标目录。检查期间按 Esc 取消，不会开始写入。
3. **看结果。** 传输开始后按 Ctrl+X 请求停止，已完成的项目会保留。按 `J` 查看本次会话最近 20 条任务记录，按 `r` 重试未完成的部分，按 `e` 导出结果。

<details>
<summary>查看目标检查界面，了解文件发生变化时如何处理</summary>

![批量复制开始前，可以核对源文件、目标目录、检查进度和取消键](docs/images/workbench/checking-copy.png)

如果源文件已变更，回到列表按 `r` 刷新，再重新选择。目标位置后来出现的同名文件不会沿用先前的覆盖决定。取消目录复制时，其他程序新放进去的文件会保留，因此可能留下需要检查的目录。

</details>

**误删后怎么恢复？** 用 `d` 移入回收站的项目，可以重新从原工作目录启动 Tersh，按 `u` 查看并恢复。原位置已有同名文件时不会覆盖。**大写 `D` 会在输入确认词后永久删除。**

<p align="right">
  <a href="#中文" title="中文目录"><img src="docs/brand/badges/menu-zh.svg" height="26" alt="目录"></a>
  <a href="README.md#jobs-and-recovery" title="Read in English"><img src="docs/brand/badges/lang-en.svg" height="26" alt="English"></a>
</p>

<a name="从设备状态进入项目目录"></a><a name="主机与趋势"></a>

### SSH 设备页

没有设备清单时，`tersh --c` 可以直接查看本机。要添加远端设备，把清单示例复制到 `~/.config/tersh/servers.json`，将示例地址替换为自己的主机和跳板信息。连接前可以先检查实际路径。

```sh
tersh --c --list-hosts      # 只查看清单和跳板路径
tersh --c                   # 启动设备面板
```

<p align="left">
  <a href="examples/servers.json"><img src="docs/brand/badges/inventory-zh.svg" height="26" alt="清单示例"></a>
  <a href="docs/shared-fleet.md#中文"><img src="docs/brand/badges/fleet-zh.svg" height="26" alt="多设备部署"></a>
  <a href="docs/hardware-manager.md#中文"><img src="docs/brand/badges/hardware-zh.svg" height="26" alt="硬件指标"></a>
</p>

![设备页展示 SSH 拓扑、选中主机的资源占用和近期趋势](docs/images/cluster-topology.png)

按 `/` 查找设备，`H` 查看 CPU、内存和 GPU，`s` 打开终端会话，`t` 进入文件工作台。要使用 `t`，请先在远端安装 Tersh。文件操作在这台机器上执行，复制缓冲区仅在当前会话中有效。

设备页沿用现有 SSH 凭据和已信任的主机密钥。

### 常用快捷键

同一个键在不同界面有不同用途。例如，`/` 在文件列表中筛选文件名，在预览中搜索正文。

| 场景 | 默认操作 |
| --- | --- |
| **目录导航** | `j` / `k` 或方向键移动 · Enter 打开 · `h` 返回上级 · `.` 切换隐藏项 |
| **文件列表** | 空格标记 · `a` 全选可见项 · `s` 排序 · `S` 反向排序 · `r` 刷新 |
| **复制与移动** | `yy` 复制 · `x` 剪切 · `p` 粘贴 · `c` 复制到 · `m` 移动到 · `n` 重命名 · `e` 编辑 |
| **路径与地点** | `yf` 复制文件名 · `yr` 相对路径 · `ya` 绝对路径 · `b` 地点 · `B` 固定 |
| **预览与日志** | `f` 切换格式 · `/` 搜索 · `n` / `N` 下一处或上一处 · `L` 跟随 · 空格暂停 |
| **任务记录** | `J` 打开记录 · `[` / `]` 切换任务 · `f` 查看失败项 · `r` 重试 · `e` 导出 |
| **设备页** | `1` / `2` / `3` 布局 · `m` 拓扑 · `P` 暂停探测 · `a` 需关注的设备 · `E` 事件 |
| **帮助与退出** | `o` 操作菜单 · `?` 快捷键 · Esc 或 Ctrl+G 取消 · `q` 返回或退出 |

<p align="right">
  <a href="#中文" title="中文目录"><img src="docs/brand/badges/menu-zh.svg" height="26" alt="目录"></a>
  <a href="README.md#keyboard-guide" title="Read in English"><img src="docs/brand/badges/lang-en.svg" height="26" alt="English"></a>
</p>

<a name="适配当前终端"></a><a name="配色与键位"></a>

### 终端设置

```sh
tersh --ui-profile mobile --theme contrast
tersh --ui-profile ssh
tersh --ui-profile desktop --no-motion
```

窄屏优先显示文件名。达到 80 列时显示侧边预览，达到 120 列时可用 `I` 切换检查栏。SSH 预设使用 ASCII 并关闭动画。设置 `NO_COLOR=1` 可关闭颜色。

<details>
<summary>自定义快捷键、在 Shell 中切换目录或关闭自动更新检查</summary>

```sh
tersh --dump-keymap > keymap.json
tersh --keymap keymap.json
```

可以只修改需要的键位，操作菜单和提示会跟着更新。在 Shell 中加载 `tersh-cd.sh` 后，可以用 `tcd` 选择要切换到的目录。

交互模式启动时会在后台检查新版本，退出前询问是否安装。设置 `TERSH_UPDATE_CHECK=off` 可关闭自动检查。

<p align="left">
  <a href="examples/keymap.json"><img src="docs/brand/badges/keymap-zh.svg" height="26" alt="键位示例"></a>
  <a href="scripts/tersh-cd.sh"><img src="docs/brand/badges/shell-zh.svg" height="26" alt="目录切换脚本"></a>
</p>

</details>

### 更新说明

**v1.5.0** 支持在写入前取消批量目标检查，加快了大目录筛选，并使用 macOS 文件事件减少跟随静态日志时的唤醒。

手动安装时，请下载对应平台的安装包和校验文件。macOS 包未使用 Developer ID 签名，也未经过 Apple 公证。

<p align="left">
  <a href="docs/releases/v1.5.0.md#中文"><img src="docs/brand/badges/notes-zh.svg" height="26" alt="更新详情"></a>
  <a href="https://github.com/QiushanHuang/Tersh/releases/latest"><img src="docs/brand/badges/download-zh.svg" height="26" alt="下载正式版"></a>
  <a href="CHANGELOG.md"><img src="docs/brand/badges/history-zh.svg" height="26" alt="版本记录"></a>
  <a href="docs/workbench-optimization.md#v150-正式包复测"><img src="docs/brand/badges/benchmarks-zh.svg" height="26" alt="性能实测"></a>
  <a href="docs/configuration.md"><img src="docs/brand/badges/guide-zh.svg" height="26" alt="配置手册"></a>
  <a href="CONTRIBUTING.md"><img src="docs/brand/badges/contribute-zh.svg" height="26" alt="参与开发"></a>
</p>

<p align="right">
  <a href="#中文" title="中文目录"><img src="docs/brand/badges/menu-zh.svg" height="26" alt="目录"></a>
  <a href="README.md#english" title="Read in English"><img src="docs/brand/badges/lang-en.svg" height="26" alt="English"></a>
</p>
