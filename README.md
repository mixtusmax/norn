# Norn

一个用来并行运行和管理多个 AI 编程 Agent 的桌面 IDE。基于 Tauri 2 + Rust + React，从零编写。

名字取自北欧神话中的三位命运女神 Norn。她们在世界之树的树根下编织过去、现在和将来的命运之线，就像 Norn 把许多 Agent 的工作编织到一起。

- 设计文档：[docs/design.md](docs/design.md)
- 当前进度：**M3 已完成**（工作区实时文件监听、左右对比 / 上下合并 Diff 视图、逐行批注与锚点重定位、一键发回给 Agent、自动生成提交说明、提交 / 推送与创建 PR），下一步是 M4（结构化聊天模式）

上级目录中的 `orca`、`cc-switch`、`freefall` 仅作为功能参考，本项目不使用它们的任何代码（见设计文档第 2 节）。

## 结构

| 路径 | 内容 |
|---|---|
| `crates/norn-protocol` | 通信协议：帧格式、JSON-RPC 消息、方法和类型定义、各平台目录 |
| `crates/norn-core` | 业务逻辑：SQLite 存储和迁移、设置、项目／工作区／会话数据、git 操作、供应商与配置安全写入、密钥存储、用量统计 |
| `presets/` | 内置供应商预设库与模型价格表（JSON，可在数据目录覆盖） |
| `crates/nornd` | 守护进程（代号 Urd）：Unix socket 服务、事件总线、PTY 终端和屏幕快照、Agent 适配和状态检测 |
| `crates/norn-client` | 客户端库：连接守护进程，守护进程没在运行时自动启动它 |
| `crates/norn-cli` | `norn` 命令行 |
| `apps/desktop` | 桌面应用：`src-tauri/` 是 Rust 桥接层，`src/` 是 React 界面 |

## 开发

需要：Rust（stable）、Node 20+、pnpm 10、[just](https://github.com/casey/just)、tauri-cli（`cargo install tauri-cli`）。Linux 还需要 WebKitGTK 4.1 等开发库（见 `.github/workflows/ci.yml`）。

```bash
cd apps/desktop && pnpm install && cd ../..
just dev-isolated   # 启动桌面应用（热重载），数据放在 /tmp/norn-dev，不影响真实数据
just dev            # 同上，但使用真实的数据目录
just check          # 运行 CI 中的全部检查
just gen-types      # 修改协议类型后，重新生成 TypeScript 类型
```

命令行：

```bash
norn project add .                 # 把当前目录（所在的 git 仓库）加为项目
norn ws new fix-login              # 新建 worktree 工作区（分支 norn/fix-login）
norn new                           # 在当前目录所在的工作区启动 Claude Code 并接入
norn new -a codex --in fix-login   # 在指定工作区启动 Codex
norn new --profile Work            # 仅对本次会话使用指定配置方案（不改动全局配置）
norn new -a shell -d -- make test  # 在后台运行一条命令
norn ls                            # 列出项目、工作区和会话状态
norn attach <会话>                 # 接入会话（会话 ID 末尾几位或标题），Ctrl+] 退出
norn stop <会话>
norn provider presets|ls|add|login|import-account|logout|test|balance|rm
norn profile ls|save|apply|rm
norn backup ls|restore <备份ID>
norn usage [--days 7] [--refresh]
norn git status|diff|commit|push|pr
norn review ls|add|send|resolve|rm
norn daemon status|start|stop
norn settings set ui.theme dark
norn events 'session.*'            # 实时打印事件
```

在工作区里放一个 `.norn/setup.sh`，新建 worktree 时会自动运行它（比如复制 `.env`、安装依赖）。

前端界面可以在浏览器里预览，不需要启动应用：开发服务器运行时打开 `http://localhost:1420/?mock`，会使用模拟数据。

设置环境变量 `NORN_HOME=<目录>` 可以把所有数据放到一个单独的目录里（测试或同时运行第二套实例时使用）。
