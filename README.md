# Norn

一个用来并行运行和管理多个 AI 编程 Agent 的桌面 IDE。基于 Tauri 2 + Rust + React，从零编写。

名字取自北欧神话中的三位命运女神 Norn。她们在世界之树的树根下编织过去、现在和将来的命运之线，就像 Norn 把许多 Agent 的工作编织到一起。

- 设计文档：[docs/design.md](docs/design.md)
- 当前进度：**M0 项目骨架已完成**，下一步是 M1（终端、Agent 会话、worktree）

上级目录中的 `orca`、`cc-switch`、`freefall` 仅作为功能参考，本项目不使用它们的任何代码（见设计文档第 2 节）。

## 结构

| 路径 | 内容 |
|---|---|
| `crates/norn-protocol` | 通信协议：帧格式、JSON-RPC 消息、方法和类型定义、各平台目录 |
| `crates/norn-core` | 业务逻辑：SQLite 存储和迁移、设置 |
| `crates/nornd` | 守护进程（代号 Urd）：单实例锁、Unix socket 服务、令牌校验、事件总线 |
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
norn daemon status|start|stop
norn settings get [key]
norn settings set ui.theme dark
norn events 'settings.*'     # 实时打印事件
norn ping
```

设置环境变量 `NORN_HOME=<目录>` 可以把所有数据放到一个单独的目录里（测试或同时运行第二套实例时使用）。
