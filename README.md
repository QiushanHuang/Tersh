<a id="english"></a>
<a id="中文"></a>

**English** · [简体中文](README.zh-CN.md)　 |　 [Install](#install) · [Keyboard guide](#keyboard-guide) · [Release notes](docs/releases/v1.5.0.md)

<picture>
  <source media="(prefers-reduced-motion: reduce)" srcset="docs/images/tersh-banner.png">
  <img src="docs/images/tersh-banner.gif" width="100%" alt="Tersh terminal demo showing a CSV preview, copy progress, a live log and an SSH host dashboard">
</picture>

**Tersh is a keyboard-driven file manager and SSH dashboard.** Check a server’s CPU and memory, open its project directory, preview a CSV and follow the log without leaving your terminal.

[![Release](https://img.shields.io/github/v/release/QiushanHuang/Tersh)](https://github.com/QiushanHuang/Tersh/releases/latest)
[![CI](https://github.com/QiushanHuang/Tersh/actions/workflows/ci.yml/badge.svg)](https://github.com/QiushanHuang/Tersh/actions/workflows/ci.yml)
[![License](https://img.shields.io/badge/license-MIT-527981)](LICENSE)
[Static preview](docs/images/tersh-banner.png)

## Install

Prebuilt releases support **macOS on Apple Silicon** and **Linux or WSL on x86-64 and ARM64**.

```sh
curl -fsSL https://raw.githubusercontent.com/QiushanHuang/Tersh/v1.5.0/scripts/install-release.sh -o install-tersh.sh
sh install-tersh.sh
tersh --version
```

The [installer](scripts/install-release.sh) selects the latest stable package, checks its SHA-256 digest and uses an existing installation or a writable directory on your PATH. A fresh installation may apply [WSL connection settings](docs/wsl-ssh.md) to recognized routes. If you prefer to install manually, download the [archive and checksum](https://github.com/QiushanHuang/Tersh/releases/latest). macOS packages are not Developer ID signed or notarized.

Already installed? Run `tersh --check-update` to check or `tersh --update` to review and install an update. Interactive sessions also check on launch and ask before installing on exit. Set `TERSH_UPDATE_CHECK=off` to disable that check.

<details>
<summary>Build from source with Rust 1.88+</summary>

```sh
cargo install --locked --git https://github.com/QiushanHuang/Tersh.git --tag v1.5.0 --bin tersh
tersh --version
```

For an existing Cargo installation, add `--force` to replace it. From a local checkout run `./scripts/install.sh`. Cargo and manual copies skip install hooks. On relevant WSL routes, review `tersh --check-install-patches` and the [patch guide](docs/wsl-ssh.md).

</details>

## Your first minute

```sh
tersh                         # Browse the current directory
tersh ./results               # Start in a project folder
tersh ./results/run.log       # Open a file in preview
tersh --c                     # Inspect this machine or configured SSH hosts
```

1. **Find a file.** Press `/`, type part of its name and press Enter to keep the matches. Press Enter again to open the selected row. In a preview, `/` searches the contents.
2. **Inspect it.** Press `f` for a structured view of CSV, JSON or a diff. For a growing log, press `L` to follow it and Space to pause.
3. **Find a command.** Back in the file list, press `o` and type `copy path`. Choose a relative or absolute path. Press `?` to see your current shortcuts.

![Tersh file list with two marked files, a CSV preview and the inspector](docs/images/workbench/workbench-survey.png)

### Copy a batch and check the result

Mark files with Space, press `yy`, open the destination and press `p`. The marks identify the batch even when the cursor moves. With no marks, the focused row is the target.

For 64 or more top-level items, a cancellable check shows the destination before any write starts. Esc cancels the check. Once the job starts, Ctrl+X requests a stop and completed items stay in place. Press `J` to inspect failures, retry unresolved items or export a result. A file that changed since listing needs a refresh with `r` and a new selection.

![Destination check showing the source list, copy count, target directory and cancellation key](docs/images/workbench/checking-copy.png)

### From a host to its files

`tersh --c` works with the local machine alone. To add hosts, adapt [servers.json](examples/servers.json) and save your private copy at `~/.config/tersh/servers.json`. Run `tersh --c --list-hosts` to check aliases, the local identity and jump routes without starting probes.

![Tersh SSH topology with host health, resource meters and trend history](docs/images/cluster-topology.png)

Press `/` to find a host, `H` to inspect its CPU, RAM and GPUs, `s` for a shell or `t` for its file workbench. Host checks use existing SSH credentials and trusted keys. Install Tersh on a remote machine to use `t`. File operations run on the machine where that workbench is open. The copy buffer stays in that session.

[Shared inventories and jump hosts](docs/shared-fleet.md) · [Hardware readings](docs/hardware-manager.md) · [Refresh and stale data](docs/configuration.md#host-attention-and-refresh)

## Keyboard guide

| Where | Default keys |
| --- | --- |
| File list | `j` / `k` or arrows move · Enter opens · `h` goes up · `.` shows hidden files · `r` refreshes |
| Selection | Space marks · `a` selects all visible rows · Esc clears marks, then the filter |
| File actions | `yy` copy · `x` cut · `p` paste · `c` copy to · `m` move to · `n` rename · `e` edit |
| Paths and places | `yf` name · `yr` relative path · `ya` absolute path · `b` places · `B` pin or unpin |
| Preview and logs | `/` search · `n` / `N` next or previous match · `L` follow log · Space pauses or resumes a log |
| Tasks | `J` progress and recent results · `[` / `]` change result · `r` retry · `e` export |
| Host dashboard | `1` / `2` / `3` layouts · `m` topology · `P` pause probes · `a` attention · `E` events |
| Help and exit | `o` actions · `?` shortcuts · Esc or Ctrl+G cancel · `q` back or quit |

**Recovery.** Press `d` to move items to managed trash. Reopen the same work directory and press `u` to restore them. Restore refuses to overwrite an existing path. `D` permanently deletes after typed confirmation. The last 20 task summaries are session-only. [Operation and recovery rules](docs/configuration.md#file-operation-boundaries)

## Fit your terminal

```sh
tersh --ui-profile mobile --theme contrast
tersh --ui-profile ssh
tersh --ui-profile desktop --no-motion
tersh --dump-keymap > keymap.json
tersh --keymap keymap.json
```

Narrow screens give filenames priority. The preview appears at 80 columns. At 120 columns, `I` toggles the inspector. The SSH profile uses ASCII and no animation. `NO_COLOR=1` disables color. Shortcuts in menus and hints follow your [keymap](examples/keymap.json).

[Configuration](docs/configuration.md) · [Shell directory picker](scripts/tersh-cd.sh) · [What changed](CHANGELOG.md) · [Design and benchmarks (中文)](docs/workbench-optimization.md) · [Contributing](CONTRIBUTING.md) · [MIT license](LICENSE)
