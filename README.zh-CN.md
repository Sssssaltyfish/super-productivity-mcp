# Super Productivity MCP

[下载发行包](https://github.com/Sssssaltyfish/super-productivity-mcp/releases/latest) · [MIT + NO CLAUDE 许可证](LICENSE) · [CI](https://github.com/Sssssaltyfish/super-productivity-mcp/actions/workflows/ci.yml)

[English](README.md) · [部署说明](docs/deployment.md) · [并发设计与写入条件](docs/writes.md) · [端到端测试](docs/testing.md)

一个用 Rust 编写的轻量 MCP 服务。它直接读取 Super Productivity 的加密 WebDAV 同步目录，支持搜索任务和备注、查询步骤、查看历史归档。无需保持桌面客户端运行。手机离线期间产生的改动会在完成同步后出现。

默认启用 **8 个只读工具**。额外的 12 个写入工具处于实验阶段，需要存储端配合。项目独立开发，已用 SP 20.4.0 网页客户端验证加密分离式同步 V3 和 schema 4。支持压缩与未压缩两种加密格式。暂不支持单文件 V2、SuperSync、未加密数据和任意未知操作的重放。

## 从 crates.io 安装

使用当前稳定版 Rust 和本机链接器，从 [crates.io](https://crates.io/crates/sp-bridge) 安装 MCP 服务。

```sh
cargo install sp-bridge --locked --bin sp-bridge
```

安装后可直接配置 [stdio](README.md#first-read)。在 Linux 上用 `command -v sp-bridge`、在 PowerShell 中用 `(Get-Command sp-bridge).Source` 查看程序路径。Cargo 只安装二进制程序。可选的检查脚本和 systemd 单元可从仓库或 Linux 发行包获取。启用实验性写入前，请先阅读[写入要求](docs/writes.md)，并在 Linux 存储主机上执行 `cargo install sp-bridge --locked --bin sp-commit`。

## 快速开始

[发行页](https://github.com/Sssssaltyfish/super-productivity-mcp/releases/latest) 提供 Linux x86-64、Linux ARM64 和 Windows x86-64 的预编译包。对照 `SHA256SUMS` 核对下载文件的 SHA-256，解压后把 `SP_BIN` 指向桥接程序的绝对路径，即可跳过编译。Linux 包还包含实验性提交服务。项目采用 The Shop 的 [MITNC-1.0](LICENSE)，使用和再分发时请留意第 2 节的排除条款。

1. 在 SP 中启用 WebDAV、Data Encryption 和分离式同步（Surgical sync），完成首次同步。找到包含 `sync-ops.json` 的实际目录。
2. 安装当前稳定版 Rust 和 C 编译工具链。在项目根目录执行下方命令，替换示例地址和用户名。地址必须以斜杠结尾。
3. 在终端分别输入 WebDAV 密码和 SP 数据加密口令。辅助脚本需要带 memfd 支持的 Linux 和 Python 3.9 以上版本。Rust 服务本身无需 Python。

```bash
cargo build --release --locked --bin sp-bridge
export SP_URL='https://dav.example.org/dav/tasks/'
export SP_USER='example'
python3 scripts/check.py
```

脚本检查只读工具和同步状态，仅输出版本及数量。若想继续启动临时服务，运行 `python3 scripts/check.py --serve`。终端会显示本次会话的令牌。按 Ctrl+C 关闭。

| 客户端参数 | 设置 |
| --- | --- |
| 传输 | Streamable HTTP |
| 地址 | `http://127.0.0.1:8765/mcp` |
| 认证 | `Authorization: Bearer <本次令牌>` |

服务只监听回环地址。若运行在远程主机，在本机另开终端运行 `ssh -N -o ExitOnForwardFailure=yes -L 127.0.0.1:8765:127.0.0.1:8765 user@host`，把最后的目标换成自己的 SSH 地址。保持隧道开启，客户端仍使用上面的本地 URL。

## 长期运行

- **直接由 MCP 客户端启动**。按 [stdio 配置示例](README.md#first-read) 使用本机二进制文件，配置 `SP_URL`、`SP_USER`、`SP_DAV_FILE` 和 `SP_KEY_FILE`。后两个值是两个密码文件的绝对路径。不要设置 `SP_LISTEN`。
- **Linux 常驻服务**。按 [安装步骤](docs/deployment.md#persistent-read-only-linux-service) 安装二进制文件和 [systemd 单元](deploy/sp-bridge.service)。将地址与用户名写入 `/etc/sp-bridge/connection`，将 DAV 密码、SP 数据加密口令和随机令牌分别存为该目录下的 `dav`、`key` 和 `token`。替换凭据后重启服务。
- **信任边界**。WebDAV 上仍是密文，桥接进程会在本机内存中解密数据。能使用 MCP 的客户端可以读取任务和历史备注。不要提交密码、真实导出或同步数据。

## 常见查询

| 工具 | 用法 |
| --- | --- |
| `sp_status` | 查看批次版本、活动库和归档数量、项目及重复规则数 |
| `sp_list_tasks` | 搜索标题和备注，设置 `include_archived=true` 可包含归档 |
| `sp_get_task` | 按 ID 获取任务、备注和步骤 |
| `sp_today` | 查看今天和逾期的开放任务，包含截止日期 |
| `sp_history` | 按完成时间倒序查询已完成任务 |
| `sp_list_projects`、`sp_list_tags`、`sp_list_recurring` | 查看项目、标签和重复规则 |

任务列表支持关键词、日期、项目、标签和分页。日期按 UTC+8 计算，每页默认 30 条，最多 100 条。`active` 包括未归档的已完成任务和步骤。`archive` 按存储位置计数。`syncVersion` 是批次序号，导入后可能很小。

## 写入限制

写入支持任务增改、步骤、完成与重开、移动、归档、删除、创建项目和标签、创建或暂停重复规则。每次变更都需要传入最新的 `revision`。遇到冲突需重新查询。若提交结果未确认，请先核对目标再决定是否重试。

写入前必须让所有客户端通过同一个 `sp-commit` 入口更新日志。普通 WebDAV 服务无法通过桥接器的写入检查。强制覆盖、修复、换密钥等操作可能触发无条件上传，入口会拒绝直接覆盖已有日志。请先在独立测试库验证 [完整部署条件与限制](docs/writes.md)。尚未验证 Android 原生网络栈的条件写入行为。
