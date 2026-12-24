# 第三方依赖

新增依赖时在这里登记：用途和许可证。只允许 MIT、Apache-2.0、BSD、MPL-2.0、ISC、Zlib 等兼容许可证（见设计文档第 2 节）。

## Rust

| Crate | 用途 | 许可证 |
|---|---|---|
| tokio | 异步运行时、Unix socket、信号 | MIT |
| serde / serde_json | 序列化、JSON-RPC 消息 | MIT / Apache-2.0 |
| thiserror / anyhow | 错误类型 | MIT / Apache-2.0 |
| bytes | 帧数据缓冲 | MIT |
| rusqlite（bundled） | SQLite 存储，内置 SQLite 源码 | MIT |
| ts-rs | 从 Rust 协议类型生成 TypeScript 类型 | MIT |
| clap | 命令行参数解析 | MIT / Apache-2.0 |
| tracing / tracing-subscriber / tracing-appender | 日志、按天切分的日志文件 | MIT |
| dirs | 平台标准目录 | MIT / Apache-2.0 |
| libc | `setsid`，让守护进程脱离启动它的会话 | MIT / Apache-2.0 |
| tauri / tauri-build | 桌面应用壳 | MIT / Apache-2.0 |
| portable-pty | 跨平台伪终端（PTY） | MIT |
| vt100 | 守护进程中的无界面终端状态（见 ADR 0001） | MIT |
| ulid | 生成按时间排序的唯一 ID | MIT |
| toml | 读取用户的 Codex 配置（通知程序串联） | MIT / Apache-2.0 |
| toml_edit | 保留注释和格式地编辑 Codex `config.toml` | MIT / Apache-2.0 |
| reqwest（rustls-tls） | 供应商连接测试和自定义余额查询 | MIT / Apache-2.0 |
| keyring | 把 API Key 存放在系统钥匙串中 | MIT / Apache-2.0 |
| sha2 | 配置文件哈希校验与外部修改检测 | MIT / Apache-2.0 |
| chrono | 解析会话记录时间戳与本地“今日”边界 | MIT / Apache-2.0 |
| notify | 监听工作区文件变更并防抖推送 `git.status` 事件 | CC0-1.0 / Artistic-2.0 |
| crossterm | `norn attach` 的原始模式和终端尺寸 | MIT |
| tauri-plugin-notification | 桌面通知 | MIT / Apache-2.0 |
| tauri-plugin-dialog | 选择文件夹、确认对话框 | MIT / Apache-2.0 |
| tempfile（仅测试） | 测试用临时目录 | MIT / Apache-2.0 |

## 前端（apps/desktop）

| 包 | 用途 | 许可证 |
|---|---|---|
| react / react-dom | 界面 | MIT |
| @tauri-apps/api | 调用 Tauri 命令、监听事件 | MIT / Apache-2.0 |
| @tauri-apps/plugin-notification / plugin-dialog | 上面两个插件的前端接口 | MIT / Apache-2.0 |
| @xterm/xterm 及 addon-fit、addon-webgl、addon-unicode11 | 终端显示 | MIT |
| vite / @vitejs/plugin-react | 开发服务器和构建 | MIT |
| tailwindcss / @tailwindcss/vite | 样式 | MIT |
| typescript | 类型检查 | Apache-2.0 |
| oxlint | 代码检查 | MIT |
| @tauri-apps/cli | `tauri` 命令 | MIT / Apache-2.0 |
