# Norn 设计文档

> 名称：**Norn**（2026-12-23 确定，见第 0.1 节）
> 版本：v0.2 草案 · 2026-12-23
> 状态：设计阶段，尚未开始编码

---

## 0. 文档约定

- 本文描述 **做什么** 和 **怎么做**。每个里程碑开工前，再把对应章节细化成独立的模块设计（`docs/modules/*.md`）。
- 标注 `[M1]`、`[M2]`…… 表示该功能所属的里程碑（见第 17 节）。
- “Agent” 指 Claude Code、Codex 这类 **外部 AI 编程 CLI**；Norn 本身不实现模型推理，只负责运行、管理和编排它们。

### 0.1 名称与命名体系

**Norn（诺恩）** 是北欧神话中的三位命运女神。她们住在世界之树 Yggdrasil 的树根下，在命运之井旁边编织所有生灵的命运之线：

| 女神 | 含义 | 在 Norn 中对应 |
|---|---|---|
| Urðr | 已经发生的 | Git 历史、会话记录、用量统计 |
| Verðandi | 正在发生的 | 正在运行的 Agent 和终端 |
| Skuld | 将要发生的 | 任务计划、编排拆分出的子任务 |

三位女神也对应这个项目的三个灵感来源：多 Agent IDE、供应商切换、语音和屏幕控制。

**模块代号**（只用于文档和界面里的称呼；程序文件名和包名统一使用 `norn-` 前缀，方便识别）：

| 模块 | 代号 | 出处 | 程序／包名 |
|---|---|---|---|
| 守护进程 | **Urd** | 命运之井，一切的根基 | `nornd` |
| 本地代理 | **Bifröst** | 连接人间和神域的彩虹桥 | `norn-proxy` |
| 通知 | **Gjallar** | 海姆达尔的号角 | 守护进程内的模块 |
| 编排出的子 Agent | **Ravens** | 奥丁派出、回来报告的乌鸦 | 界面里的称呼 |
| 全局总览面板 | **Hliðskjálf** | 奥丁的王座，能看到九个世界 | 界面里的称呼 |

**名称占用情况**（2026-12-23 查询）：

| 位置 | 结果 | 处理方式 |
|---|---|---|
| crates.io `norn` | 已被占用（一个下载量很少的编译器库） | 只使用带前缀的 crate 名：`nornd`、`norn-cli`、`norn-protocol` 等目前都可用；`norn-core` 等名称在发布前再确认 |
| npm `norn` | 已被占用（一个 JS 语法工具） | 使用作用域包 `@norn/*`（`@norn/protocol` 目前可用），或者不发布到 npm |
| GitHub | 没有知名的同名项目。有几个小型 AI 相关项目也叫 Norn（都在 20 星以下，比如一个 issue 跟踪工具、一个 Agent 运行时、一个编程 Agent 记忆工具） | 对外宣传时使用 “Norn IDE”，以便区分 |
| 域名 | `norn.com`、`norn.ai`、`norn.io`、`norn.app`、`norn.sh` 都已被注册；`getnorn.dev` 也已被注册 | `norn.dev`、`nornide.dev`、`norn.build` 查不到 DNS 记录，**可能**还能注册，以注册商查询结果为准 |
| 商标 | 未查询 | 如果打算商用，正式发布前要单独查询 |

---

## 1. 背景与目标

### 1.1 一句话定位

**Norn 是一个用来并行运行和管理多个 AI 编程 Agent 的桌面 IDE。** 它内置供应商（中转站）切换和本地模型路由，后期还会支持语音输入和屏幕操作。

### 1.2 目标

| # | 目标 | 说明 |
|---|---|---|
| G1 | 多 Agent 并行 | 同时运行多个 Agent，每个在独立的 git worktree 里工作，互不干扰 |
| G2 | 不依赖界面运行 | Agent 运行在后台守护进程里；关掉或重启界面，Agent 不中断 |
| G3 | 终端和聊天两种模式 | 同一个会话既可以看原始终端，也可以看结构化的聊天界面 |
| G4 | 审查闭环 | 查看 diff → 逐行批注 → 发回给 Agent 修改 → 提交 → 生成 PR |
| G5 | 供应商一键切换 | 内置预设，一键把各个 CLI 切换到某个官方 API 或中转站，不需要手改配置 |
| G6 | 本地模型路由 | 本地代理负责接口格式转换、故障转移和模型映射 |
| G7 | 编排 | 一个主 Agent 拆分任务，启动多个子 Agent，最后汇总结果 |
| G8 | 统一管理 | 集中管理 MCP、Skills 和提示词，并同步到各个 CLI |
| G9 | 语音和屏幕 | 按键说话；Agent 能看屏幕、操作鼠标和键盘，关键操作前需要确认 |
| G10 | 远程和移动端 | 连接远程服务器上的守护进程；用手机接收通知并回复 |

### 1.3 非目标（至少 1.0 之前不做）

- 不自己训练或运行大模型。
- 不做成完整的通用代码编辑器（不对标 VS Code 的插件生态）。编辑器只用来查看、做少量修改和审查。
- 不做 Slack、Linear、GitHub 机器人，也不做云端虚拟机托管。
- 不做团队协作和账号体系。

### 1.4 目标平台

- **首选 Linux**（开发者主力机），其次 macOS，再次 Windows。
- 每个里程碑至少保证 Linux 能运行；macOS 和 Windows 允许稍后跟进。

---

## 2. 原创性原则（Clean-room）

`../orca`、`../cc-switch`、`../freefall` 三个项目 **只作为功能参考**。

1. 允许做的：阅读它们的 README、文档、发布说明，以及**实际使用时观察到的行为**，并用自己的话写成功能需求。
2. 不允许做的：复制或改写它们的源代码、类型定义、配置结构、提示词、测试用例、图标、图片、文案、名称和 Logo。
3. 写代码时以本文档和 `docs/modules/*.md` 为依据，**不对照参考项目的源码来写**。
4. 可以遵循**公开的标准和接口**：MCP、ACP（Agent Client Protocol）、JSON-RPC、各个 CLI 官方公开的配置文件格式和输出格式。这些属于公共接口，不属于参考项目。
5. 第三方依赖只能使用许可证兼容的开源库（MIT、Apache-2.0、BSD、MPL-2.0），新增依赖要记录在 `docs/dependencies.md`。

---

## 3. 术语

| 术语 | 含义 |
|---|---|
| **Project（项目）** | 用户添加到 Norn 的一个 git 仓库（或普通目录） |
| **Workspace（工作区）** | 项目下的一个工作目录。可以是主目录，也可以是 Norn 创建的 git worktree。一个任务通常对应一个工作区 |
| **Agent Kind（Agent 类型）** | 一种外部 CLI，比如 `claude-code`、`codex`、`gemini`、`opencode` |
| **Session（会话）** | 在某个工作区里运行的一个 Agent 实例，有自己的生命周期和历史记录 |
| **Terminal（终端）** | 守护进程管理的一个伪终端（PTY）。一个会话至少有一个终端，用户也可以开普通 shell 终端 |
| **Provider（供应商）** | 一个模型 API 的来源，比如官方 Anthropic、OpenAI，或某个中转站 |
| **Profile（配置方案）** | 一组 “Agent 类型 → 供应商 + 模型” 的映射，可以一键切换 |
| **Daemon（守护进程）** | `nornd`，后台常驻的核心进程 |
| **Client（客户端）** | 连接守护进程的任何程序：桌面界面、`norn` 命令行，以后还有手机 App |

---

## 4. 总体架构

### 4.1 进程模型

```
┌─────────────────────────────────────────────────────────────┐
│  桌面应用（Tauri）                                           │
│  ┌───────────────────────────┐    ┌──────────────────────┐  │
│  │ WebView：React 界面        │◄──►│ Tauri Rust 层（桥接） │  │
│  │ xterm.js / 编辑器 / 面板   │    │ 窗口、托盘、快捷键     │  │
│  └───────────────────────────┘    └──────────┬───────────┘  │
└──────────────────────────────────────────────┼──────────────┘
                                               │ 本地 IPC
                                               │（Unix socket / Windows 命名管道）
┌──────────────────────────────────────────────▼──────────────┐
│  nornd（守护进程，独立的 Rust 程序，后台常驻）                 │
│                                                             │
│  ┌─────────┐ ┌──────────┐ ┌─────────┐ ┌─────────┐ ┌───────┐ │
│  │ 终端管理 │ │ 会话管理  │ │ 工作区  │ │ 供应商  │ │ 代理   │ │
│  │ PTY     │ │ 状态检测  │ │ Git     │ │ 配置写入│ │ [M5]  │ │
│  └────┬────┘ └──────────┘ └─────────┘ └─────────┘ └───────┘ │
│       │      ┌──────────┐ ┌─────────┐ ┌─────────┐           │
│       │      │ 编排 [M6] │ │ MCP 等  │ │ 事件总线 │  SQLite   │
│       │      └──────────┘ └─────────┘ └─────────┘           │
└───────┼─────────────────────────────────────────────────────┘
        │ 启动子进程（运行在 PTY 里）
        ▼
   claude / codex / gemini / bash ……

   其他客户端：norn（命令行）、远程客户端 [M9]、手机 App [M9]
   → 都通过同一套协议连接 nornd
```

### 4.2 关键决策

| # | 决策 | 理由 |
|---|---|---|
| D1 | **核心逻辑全部放在独立的守护进程 `nornd` 里**，界面只负责显示 | 实现 G2（关掉界面 Agent 不中断）；远程和移动端可以直接复用 |
| D2 | 守护进程和 Tauri 后端**都用 Rust 写**，放在同一个 Cargo workspace 里，共享协议和类型定义的 crate | 只维护一种后端语言；类型在编译期检查 |
| D3 | 客户端和守护进程之间使用 **JSON-RPC 2.0 + 事件推送**；终端数据走单独的二进制帧 | 结构简单，容易调试；终端是高频数据，需要单独优化 |
| D4 | 本地连接使用 **Unix socket（Windows 用命名管道）**，不开放 TCP 端口 | 避免本机其他程序或网页访问；用文件权限控制访问 |
| D5 | WebView **不直接连接守护进程**，由 Tauri Rust 层转发 | WebView 不能使用 Unix socket；也减少暴露面 |
| D6 | Agent 一律以**外部 CLI 的方式运行在 PTY 里**，不嵌入它们的 SDK | 保持跟各家 CLI 的功能同步；用户直接使用自己的订阅和配置 |
| D7 | 守护进程里为每个终端维护一个**无界面的终端状态机**（headless VT） | 界面重新连接时，可以立刻画出当前屏幕，不需要回放全部输出 |
| D8 | 数据存储使用 **SQLite**（WAL 模式）；密钥存放在**系统钥匙串** | 可靠、零运维；密钥不以明文写进数据库 |

### 4.3 守护进程的生命周期

1. 桌面应用启动时，先尝试连接 `$XDG_RUNTIME_DIR/norn/nornd.sock`（macOS 用 `~/Library/Application Support/Norn/run/`）。
2. 连接失败就启动 `nornd`（脱离父进程，单独成为后台进程），然后等待 socket 就绪，超时时间 5 秒。
3. 用**锁文件**（`nornd.lock` + `flock`）保证同一个用户只运行一个守护进程。
4. 守护进程**不会**因为界面退出而退出。退出条件：用户主动选择“退出并停止所有 Agent”，或者执行 `norn daemon stop`。
5. **版本不一致时**：如果界面版本比守护进程新，就提示用户；在没有正在运行的会话时，自动重启守护进程。如果有正在运行的会话，就等用户确认后再重启。为此，协议需要带版本号（见 5.2 节）。

---

## 5. 通信协议（norn-protocol）

### 5.1 传输层

- 连接建立后，第一条消息是握手：
  ```json
  {"jsonrpc":"2.0","id":1,"method":"hello",
   "params":{"client":"desktop","clientVersion":"0.1.0","protocol":1,"token":"..."}}
  ```
- 本地 socket 的访问控制依靠文件权限（`0600`）。同时还要校验令牌，令牌保存在 `$DATA/nornd.token`（`0600`）。远程连接 [M9] 必须使用令牌，并且启用 TLS。
- 帧格式：**4 字节长度 + 1 字节类型 + 数据**。
  - 类型 `0x01`：JSON 消息（请求、响应、事件）
  - 类型 `0x02`：终端数据。数据部分为 `terminal_id (u64) + 原始字节`，不做 JSON 和 base64 编码

### 5.2 版本

- `protocol` 是一个整数。只做向后兼容的修改时（新增方法、新增可选字段）不改版本号；有不兼容的修改时加 1。
- 守护进程在握手响应中返回自己支持的版本范围，客户端据此判断是否可以连接。

### 5.3 方法命名

格式为 `领域.动作`，例如：

```
project.list / project.add / project.remove
workspace.list / workspace.create / workspace.archive / workspace.delete
session.start / session.stop / session.list / session.send / session.attach
terminal.open / terminal.write / terminal.resize / terminal.attach / terminal.detach / terminal.close
git.status / git.diff / git.commit / git.push / git.prDraft
provider.list / provider.save / provider.delete / provider.test
profile.list / profile.apply
settings.get / settings.set
```

### 5.4 事件（守护进程 → 客户端）

客户端调用 `events.subscribe` 订阅主题，守护进程以 JSON-RPC notification 的形式推送：

```json
{"jsonrpc":"2.0","method":"event","params":{
  "topic":"session.status","seq":1042,
  "data":{"sessionId":"s_01H...","status":"waiting_input","since":"2026-12-23T08:00:00Z"}}}
```

- 每个事件带递增的 `seq`。客户端断线重连后，传入 `sinceSeq`，守护进程补发缓存里的事件（最多保留最近 1 万条）。缓存里已经没有的，就让客户端重新拉取完整状态。
- 主要主题：`session.*`、`terminal.*`、`workspace.*`、`git.*`、`provider.*`、`usage.*`、`notify`。

### 5.5 Schema

- 协议的类型在 Rust crate `norn-protocol` 里定义（`serde`），然后用 `ts-rs` 或 `specta` **自动生成 TypeScript 类型**，前端不手写协议类型。

---

## 6. 终端子系统 [M1]

### 6.1 职责

- 创建和管理 PTY（使用 `portable-pty` crate，支持 Linux、macOS 和 Windows ConPTY）。
- 读取输出 → 写入无界面终端状态机 → 广播给已连接的客户端。
- 接收客户端的输入和窗口大小变化。

### 6.2 无界面终端状态机（D7）

- 每个终端在守护进程中维护一个 VT 解析器和屏幕缓冲区。候选库：`vt100` 或 `alacritty_terminal`，M1 开工前对比后选定。
- 客户端 `terminal.attach` 时，守护进程返回：
  1. **当前屏幕快照**：序列化成一段 ANSI 字节流，写入 xterm.js 后就能还原屏幕
  2. 之后持续推送增量输出
- 滚动历史保存在环形缓冲区中，默认 1 万行，可以配置。另外异步写入磁盘（`$DATA/terminals/<id>.log`，压缩分段保存），用于全文搜索和会话回看。

### 6.3 背压与性能

- 每个客户端连接有一个发送队列。队列积压超过阈值（比如 4 MB）时，丢弃中间的增量数据，改为重新发送一次屏幕快照。**任何一个客户端慢，都不能拖慢 PTY 的读取。**
- 合并输出：每 4～8 毫秒，或者积累到 64 KB 时，发送一次。
- 目标：持续输出 `cat` 大文件时，界面不卡顿，守护进程 CPU 占用低于一个核心。

### 6.4 环境变量

- 启动 Agent 前，先读取用户的**登录 shell 环境**（执行一次 `$SHELL -l -i -c env`，结果缓存起来）。这样 GUI 启动时也能拿到用户的 PATH 和 nvm、pyenv 等设置。
- Norn 自己注入的变量统一以 `NORN_` 开头：`NORN_SESSION_ID`、`NORN_WORKSPACE_ID`、`NORN_SOCKET`。
- 供应商相关的变量**不通过环境变量注入**，而是写入各个 CLI 的配置文件（见第 10 节），避免和用户自己的配置冲突。只有用户明确选择“只对这个会话生效”的时候才通过环境变量注入。

---

## 7. Agent 适配层 [M1 起]

### 7.1 适配器接口

每种 Agent 类型实现一个适配器。在 Rust 中是一个 trait，下面是概念示意：

```rust
trait AgentAdapter {
    fn kind(&self) -> AgentKind;                       // "claude-code"、"codex"……
    fn detect(&self) -> Option<InstalledAgent>;        // 是否已安装、版本、路径
    fn launch(&self, req: &LaunchRequest) -> LaunchSpec; // 启动命令、参数、环境、工作目录
    fn resume(&self, req: &ResumeRequest) -> Option<LaunchSpec>; // 恢复历史会话
    fn status_source(&self) -> StatusSource;           // 状态检测方式（见 7.2）
    fn structured_mode(&self) -> Option<StructuredSpec>; // 聊天模式（见 7.3）[M4]
    fn config_writer(&self) -> Option<&dyn ConfigWriter>; // 供应商配置写入（见第 10 节）[M2]
}
```

M1 只实现 `claude-code`、`codex` 和 `shell` 三种类型。其他类型（`gemini`、`opencode` 等）后续逐个添加，每添加一种都要有对应的测试。

### 7.2 会话状态检测

会话状态包括：`starting` → `working` / `waiting_input` / `idle` → `exited(code)`

按可靠程度从高到低，依次使用以下方式：

1. **CLI 官方的 hooks 机制**：Claude Code 和 Codex 都支持在特定事件（开始处理、需要确认、结束一轮等）时执行一个命令。Norn 提供一个很小的程序 `norn-hook`，它通过 `NORN_SOCKET` 把事件发给守护进程。
   - hooks 的注册方式：**只对 Norn 启动的会话生效**。优先使用各个 CLI 支持的“额外配置文件 / 命令行参数”来加载 hooks；如果 CLI 不支持，就写入用户配置文件，并用 `NORN_SESSION_ID` 判断，不是 Norn 启动的会话就直接退出，不做任何事。
2. **结构化输出**（聊天模式下，见 7.3 节）：直接从事件流得到状态。
3. **兜底的启发式判断**：一段时间没有输出，并且屏幕上出现了已知的提示特征 → 判断为 `waiting_input`。这种方式只作为兜底，并在界面上标注为“推测”。

状态变成 `waiting_input` 时，发出 `notify` 事件，由桌面端弹出系统通知，移动端发送推送 [M9]。

### 7.3 聊天模式（结构化模式）[M4]

- 优先使用各个 CLI 官方的**机器可读接口**，比如 Claude Code 的 stream-json 输入输出模式、Codex 的 JSON 事件或 app-server 接口，或者标准的 **ACP（Agent Client Protocol）**。
- 守护进程把各家不同的事件，统一转换成 Norn 自己的消息模型：

```
Message { id, role: user|assistant|tool|system, parts: [Part], ts }
Part = Text | Thinking | ToolCall{name,input,status} | ToolResult{output,isError}
     | FileEdit{path,diff} | Approval{request,choices} | Error
```

- **终端模式和聊天模式之间切换**：利用 CLI 的“恢复会话”能力。停止当前模式下的进程，再用相同的会话 ID 以另一种模式启动。上下文由 CLI 自己保存，Norn 只需要记住会话 ID。
- 具体的接口格式以 M4 开工时各个 CLI 的官方文档为准，在 `docs/modules/chat-mode.md` 里详细设计。

---

## 8. 工作区与 Git [M1 / M3]

### 8.1 工作区 [M1]

- 新建任务时有两种选择：
  1. **在新的 worktree 里工作**（默认）：执行 `git worktree add <path> -b <branch> <base>`。
     - 路径：`<项目父目录>/.norn-worktrees/<项目名>/<短名称>`，可以配置
     - 分支名：`norn/<短名称>`，可以配置前缀
  2. **直接在主目录工作**
- 创建后**自动执行初始化**：如果项目根目录有 `.norn/setup.sh`（或在设置中配置了命令），就在新的工作区里执行它，比如复制 `.env`、执行 `pnpm install`。
- 工作区生命周期：`active` → `archived`（保留目录，隐藏）→ `deleted`（执行 `git worktree remove`，有未提交的修改时需要二次确认）。
- **大仓库优化**（后期）：在支持写时复制（CoW）的文件系统上（btrfs、APFS、XFS reflink），用 reflink 复制 `node_modules` 等依赖目录。这一项排在 M1 之后。

### 8.2 Git 操作

- 统一**调用系统的 `git` 命令**（不使用 libgit2），保证跟用户的 git 配置、hooks 和凭据完全一致。
- 封装一个 `GitRunner`：所有 git 命令都设置超时；同一个仓库的写操作排队执行，不并发；输出统一解析（`--porcelain=v2`、`-z`）。
- 文件变化监听：使用 `notify` crate 监听工作区，防抖 300 毫秒后推送 `git.status` 事件。

### 8.3 审查 [M3]

- **Diff 视图**：左右对比或上下合并两种显示方式；可以选择对比的范围（未暂存 / 已暂存 / 相对于基准分支 / 某个提交）。
- **逐行批注**：在 diff 的某一行或某个范围上写批注。批注保存在数据库里，跟文件路径、行号和内容哈希关联；代码变化后尽量把批注重新定位到对应位置，定位不到就标记为“已失效”。
- **发回给 Agent**：选择若干条批注，一键组装成一条结构化的消息（文件、行号、代码片段、批注内容），发给这个工作区对应的会话。
- **提交和 PR**：
  - 根据 diff 生成提交说明的草稿。调用一次模型，使用当前配置方案里的供应商；用户可以修改后再提交。
  - 推送后，调用 `gh pr create` 创建 PR（需要安装 GitHub CLI）。
  - CI 检查失败或者 PR 收到评论时，可以一键把相关内容发回给 Agent。这一项排在 M3 后半段。

---

## 9. 数据存储

### 9.1 目录结构

| 内容 | Linux | macOS |
|---|---|---|
| 配置和数据 | `~/.local/share/norn/` | `~/Library/Application Support/Norn/` |
| 运行时（socket、锁文件） | `$XDG_RUNTIME_DIR/norn/` | `…/Norn/run/` |
| 日志 | `~/.local/state/norn/logs/` | `~/Library/Logs/Norn/` |

### 9.2 SQLite 表结构（初稿）

```sql
-- 所有 id 使用 ULID 文本；时间统一用 UTC 毫秒整数
CREATE TABLE project   (id TEXT PRIMARY KEY, name TEXT, root_path TEXT UNIQUE,
                        default_branch TEXT, settings_json TEXT, created_at INTEGER);
CREATE TABLE workspace (id TEXT PRIMARY KEY, project_id TEXT REFERENCES project(id),
                        name TEXT, path TEXT UNIQUE, branch TEXT, base_ref TEXT,
                        kind TEXT CHECK(kind IN ('main','worktree')),
                        state TEXT CHECK(state IN ('active','archived','deleted')),
                        created_at INTEGER, updated_at INTEGER);
CREATE TABLE session   (id TEXT PRIMARY KEY, workspace_id TEXT REFERENCES workspace(id),
                        agent_kind TEXT, agent_session_ref TEXT,   -- CLI 自己的会话 ID，用于恢复
                        title TEXT, status TEXT, mode TEXT CHECK(mode IN ('terminal','chat')),
                        profile_id TEXT, parent_session_id TEXT,   -- 编排时指向父会话 [M6]
                        created_at INTEGER, ended_at INTEGER);
CREATE TABLE terminal  (id TEXT PRIMARY KEY, session_id TEXT, workspace_id TEXT,
                        command TEXT, cols INTEGER, rows INTEGER,
                        pid INTEGER, exit_code INTEGER, log_path TEXT,
                        created_at INTEGER, closed_at INTEGER);
CREATE TABLE review_note (id TEXT PRIMARY KEY, workspace_id TEXT, path TEXT,
                        line_start INTEGER, line_end INTEGER, anchor_hash TEXT,
                        body TEXT, state TEXT, created_at INTEGER);
CREATE TABLE provider  (id TEXT PRIMARY KEY, name TEXT, preset_id TEXT,
                        api_style TEXT,         -- anthropic | openai-chat | openai-responses | gemini
                        base_url TEXT, secret_ref TEXT,  -- 指向系统钥匙串的条目，不保存明文
                        models_json TEXT, extra_json TEXT, created_at INTEGER);
CREATE TABLE profile   (id TEXT PRIMARY KEY, name TEXT, mapping_json TEXT,  -- agent_kind -> {provider_id, model}
                        is_active INTEGER, created_at INTEGER);
CREATE TABLE usage_event (id INTEGER PRIMARY KEY, ts INTEGER, session_id TEXT,
                        provider_id TEXT, model TEXT, input_tokens INTEGER, output_tokens INTEGER,
                        cache_read_tokens INTEGER, cache_write_tokens INTEGER,
                        cost_micros INTEGER, source TEXT);  -- proxy | transcript
CREATE TABLE config_backup (id TEXT PRIMARY KEY, target_path TEXT, content BLOB,
                        reason TEXT, created_at INTEGER);
CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY, applied_at INTEGER);
```

- 每次升级数据库结构都写一个按版本号编号的迁移脚本，守护进程启动时自动执行。执行前先备份数据库文件。

---

## 10. 供应商与配置方案 [M2]

### 10.1 功能

- **预设库**：内置常见的官方 API 和中转站模板（名称、接口风格、Base URL、推荐模型）。预设以 JSON 数据文件的形式随程序发布，可以单独更新，**自己整理，不照搬参考项目**。
- **添加供应商**：选择预设或自定义 → 填写 Key → 点击“测试连接”（发送一个很短的请求，验证 Key 有效、模型可用，并显示延迟）。
- **配置方案**：一组 “Agent 类型 → 供应商 + 模型” 的映射。切换配置方案时，把对应的设置写入各个 CLI 的配置文件。
- **生效范围**：
  - **全局**：修改用户的 CLI 配置文件，在 Norn 外面使用 CLI 时同样生效（默认）
  - **只对某个会话生效**：通过环境变量或命令行参数注入，不修改任何文件

### 10.2 配置写入器（ConfigWriter）—— 安全要求

这是最容易损坏用户数据的模块，必须遵守以下规则：

1. **只修改必要的字段**（地址、Key、模型）。用户的其他内容（其他设置、hooks、MCP、注释、格式）必须**原样保留**。
   - JSON / JSONC：使用能保留格式和注释的编辑方式，只修改目标字段的值。
   - TOML：使用 `toml_edit`，它能保留格式和注释。
2. **写入前备份**：把原文件内容保存到 `config_backup` 表，保留最近 20 份，可以在界面上一键恢复。
3. **原子写入**：先写临时文件，`fsync` 后再 `rename` 替换原文件；保持原文件的权限不变。
4. **检测外部修改**：写入前比较文件的修改时间和哈希值。如果文件在 Norn 读取之后被其他程序修改过，就重新读取后再修改，不覆盖别人的修改。
5. **Key 不写进 Norn 的数据库**：只存放在系统钥匙串里（使用 `keyring` crate）。写入 CLI 配置文件时，尽量使用环境变量引用或者 CLI 支持的“从命令获取 Key”的方式；只有 CLI 只支持明文的时候才写明文，并在界面上提示用户。
6. 每个写入器都要有针对真实配置文件样例的**单元测试**：修改前后进行对比，确认只有目标字段发生了变化。

### 10.3 用量和额度

- 数据来源：
  1. **本地代理**统计 [M5]：最准确
  2. **解析 CLI 自己的会话记录文件**：不开代理也能统计，作为兜底
- 价格表：随程序发布一个模型价格的 JSON 文件，用户可以修改，用于计算费用。
- 额度和余额：不同中转站的查询接口不一样，提供“自定义查询”配置（URL + 从返回结果中提取余额的 JSON 路径）。

---

## 11. 本地代理 [M5]

- 在 `127.0.0.1` 的随机端口上运行一个 HTTP 代理（`axum` + `reqwest` / `hyper`），以 `nornd` 内部模块的形式运行，可以单独开关。
- 需要走代理的 CLI，其 Base URL 指向 `http://127.0.0.1:<port>/<路由名>`，代理使用的令牌是 Norn 自己生成的本地令牌，不是真实的 Key。
- 功能，按实现顺序：
  1. **透传 + 统计**：原样转发请求，流式转发 SSE，同时记录用量
  2. **故障转移**：给一个路由配置多个上游；遇到连接失败、5xx 或 429 时自动切换到下一个，并带熔断（连续失败后暂时停用该上游，过一段时间再尝试恢复）
  3. **模型映射**：把请求里的模型名改写成上游实际使用的模型名
  4. **接口格式转换**：Anthropic Messages ↔ OpenAI Chat Completions / Responses。这一项最复杂，需要处理工具调用、流式输出、思考内容和图片等，每种组合都要有完整的录制回放测试
- 安全：只监听本机回环地址；必须验证本地令牌；日志里不记录请求内容和 Key（默认只记录元数据）。

---

## 12. 编排 [M6]

- **目标**：用户把一个大任务交给“主 Agent”。主 Agent 把任务拆成若干子任务，为每个子任务创建新的工作区并启动子 Agent。子 Agent 完成后，主 Agent 汇总结果。
- **实现方式**：Norn 提供一个 **MCP 服务器**（`norn mcp`，通过 stdio 运行），在启动主 Agent 时挂载给它。它提供的工具包括：
  - `spawn_worker(task, agent_kind?, base_ref?)` → 返回 worker id
  - `worker_status(id)` / `list_workers()`
  - `wait_workers(ids, timeout)`
  - `worker_result(id)` → 最后的回复 + diff 摘要
  - `send_to_worker(id, message)`
  - `stop_worker(id)`
- **约束**：可以同时运行的子 Agent 数量有上限（默认 4 个）；子 Agent 不能再继续派生子 Agent（默认只允许一层）；所有子 Agent 都显示在界面上，用户可以随时介入或停止。
- **合并结果**：由主 Agent 或者用户决定，把子 Agent 的分支合并（或 cherry-pick）到主分支。Norn 提供合并预览和冲突提示。

---

## 13. MCP、Skills 和提示词的统一管理 [M7]

- 在 Norn 里维护一份 MCP 服务器、Skills 和提示词文件的**总清单**。
- 每一项都可以单独勾选要同步到哪些 CLI，Norn 负责把它写入各个 CLI 的配置文件。写入时同样遵守第 10.2 节的安全规则。
- 可以从某个 CLI 的现有配置中**导入**已有的条目。
- 冲突处理：如果某个 CLI 里已经有同名的条目，并且内容不同，就让用户选择保留哪一个，不静默覆盖。

---

## 14. 语音与屏幕操作 [M8]

### 14.1 语音输入

- 使用全局快捷键，按住说话、松开结束。
- 默认使用**本地语音识别**（whisper.cpp，作为子进程或通过本地 HTTP 调用），语音不离开本机；也可以选择云端语音识别服务。
- 识别出的文字先显示在输入框里，用户可以修改，确认后再发给当前会话。之后可以加一个“说完直接发送”的开关。

### 14.2 屏幕操作

- 以 **MCP 服务器** 的形式提供给 Agent：`screenshot`、`click`、`type`、`key`、`scroll`、`find_element`（优先使用系统的无障碍接口来定位界面元素，找不到再用视觉识别）。
- 平台实现：
  - Linux X11：XTest + XGetImage；Wayland：通过 xdg-desktop-portal（RemoteDesktop、ScreenCast）
  - macOS：ScreenCaptureKit + CGEvent + AX API
  - Windows：Windows Graphics Capture + SendInput + UI Automation
- **安全**（必须实现）：
  1. 默认是**演示模式**（dry-run）：只在屏幕上标出准备点击的位置，不实际操作
  2. 发送消息、删除、付款、输入密码之类的操作，执行前必须由用户确认
  3. 有一个全局的紧急停止快捷键（比如连按两次 Esc）；用户移动鼠标或按键盘时，自动暂停 Agent 的操作
  4. 不读取密码框的内容；可以把某些应用设置成不截图
  5. 所有操作都记录到审计日志里

---

## 15. 远程与移动端 [M9]

- `nornd` 可以运行在远程服务器上（只用命令行，不需要界面）。桌面端通过 **SSH 端口转发**连接远程守护进程的 socket，这是首选方式，不需要额外开放端口。
- 移动端：守护进程提供一个可选的 TLS WebSocket 入口，第一次连接时扫描二维码配对，交换长期令牌。手机上可以查看会话列表、收到“需要处理”的通知、在聊天模式里回复。
- 这部分在 M9 开工前单独写设计文档，重点是认证和安全审查。

---

## 16. 前端设计

### 16.1 布局（初稿）

```
┌───────────┬────────────────────────────────────────────┬────────────┐
│ 项目       │ 标签栏：[会话 A ●] [会话 B ⏸] [终端] [Diff]  │ 右侧面板     │
│  ▸ repo-1 │────────────────────────────────────────────│ （可折叠）   │
│   · 任务 1 │                                            │ · 文件变更   │
│   · 任务 2 │          主区域：终端 / 聊天 / Diff /        │ · 批注       │
│  ▸ repo-2 │          编辑器，可以左右或上下分屏            │ · 用量       │
│           │                                            │            │
│───────────│────────────────────────────────────────────│            │
│ 配置方案 ▾ │ 状态栏：守护进程状态 · 当前供应商 · 今日费用    │            │
└───────────┴────────────────────────────────────────────┴────────────┘
```

- 左侧栏按“项目 → 工作区”分组，每个工作区显示会话状态：运行中、等待输入（醒目颜色）、空闲、出错。
- 快捷键优先：命令面板（`Ctrl+K`）、快速切换工作区、新建任务。

### 16.2 技术要点

- 状态管理：Zustand。按领域拆分 store，组件只订阅自己需要的那一小部分状态，避免整个应用跟着重新渲染。
- 终端：xterm.js + WebGL 渲染。**只有可见的终端才挂载渲染器**；隐藏的终端在守护进程里继续运行，切换回来时通过屏幕快照恢复（D7）。
- 长列表使用虚拟滚动。
- 国际化：从第一天起就把文案放进语言资源文件，先做中文和英文。
- 设计风格：自己设计，不模仿参考项目的界面。先定义一套设计规范（颜色、间距、字体），写在 `docs/design-system.md`。

---

## 17. 里程碑

每个里程碑都有**验收标准**，全部满足才算完成。

### M0 项目骨架
- Cargo workspace：`norn-protocol`、`nornd`、`norn-cli`、`norn-desktop`（Tauri）。
- 前端：Vite + React + TS + Tailwind，协议类型自动生成。
- 守护进程：能启动、单实例、握手、`settings.get/set`、日志、SQLite 迁移。
- CI：`cargo clippy`、`cargo test`、前端 lint 和类型检查。
- **验收**：打开应用 → 自动启动守护进程 → 界面显示“已连接 + 守护进程版本”；关掉界面后守护进程仍在运行；再次打开时连接到同一个守护进程。
- **状态（2026-12-23）：已完成。** 验收在 Linux 上手动验证通过；另外还验证了守护进程被停掉后应用会自动重新拉起它。端到端测试 `crates/nornd/tests/daemon.rs` 覆盖了启动、单实例、权限、令牌、协议版本、设置、事件重放和重启后数据保留。
  - 实现上与设计稍有不同：客户端启动守护进程时，通过 `--data-dir`、`--runtime-dir`、`--log-dir` 参数显式传入目录，保证两边使用的路径一致。
  - 遗留到后续：发布包里还没有打包 `nornd`（需要配置成 Tauri sidecar，在第一次正式打包前完成）；还没有托盘图标（需要 `libayatana-appindicator3-dev`）；Windows 尚不支持。
  - 已知问题：在没有 3D 加速的虚拟机里，WebKitGTK 可能出现渲染问题。如果窗口白屏，可以设置环境变量 `WEBKIT_DISABLE_DMABUF_RENDERER=1` 再启动。

### M1 核心：终端 + Agent + 工作区
- 添加项目；新建工作区（worktree 或主目录）；初始化脚本。
- 在工作区中打开 shell、Claude Code 和 Codex 会话；多标签、分屏。
- 无界面终端状态机，重新连接时恢复屏幕；滚动历史持久化。
- 通过 hooks 检测状态，等待输入时发送系统通知。
- `norn` 命令行：`norn ls`、`norn attach <session>`、`norn new <project> --agent claude`。
- **验收**：同时运行 3 个 Agent，分别在 3 个 worktree 里修改代码；关掉界面 10 分钟后再打开，3 个会话都在继续运行，屏幕显示正确；Agent 等待确认时能收到通知。
- **状态（2026-12-23）：已完成。** 验收：在 3 个 worktree 里各运行一个会话（2 个持续输出的 shell 循环、1 个真实的 Claude Code），关闭桌面应用 10 分 5 秒后重新打开，3 个会话都在继续运行（循环计数从开始一直增加到 63），应用连回同一个守护进程；Claude Code 的“信任此文件夹”提示被正确识别为“需要处理”并发出通知。端到端测试 `crates/nornd/tests/sessions.rs` 覆盖项目、worktree、初始化脚本、终端读写和重新连接恢复、hooks、通知、删除和守护进程重启。
- 实现与设计不同或做了补充的地方：
  - **终端状态机选用 vt100**（ADR 0001，关闭待定问题 Q2）。滚动历史目前只保存在内存里（每个终端 1 万行），**写入磁盘留到后续**。
  - **Codex 的状态来源改用 `notify`**：Codex 的 hooks 需要用户先“信任”才会运行，所以改为在启动时通过 `-c notify=[...]` 注入通知程序（事件：一轮结束、请求批准）。如果用户自己已经配置了 notify，`norn hook` 会在报告后接着调用用户原来的程序。Claude Code 仍按设计通过 `--settings` 注入 hooks，不修改任何用户文件。
  - **启动阶段的提示**：Claude Code 在“信任此文件夹”等提示被确认之前不会触发 hooks。新增启发式规则：Agent 处于 starting 状态且 4 秒没有新输出，就判断为“需要处理”并发通知。
  - **Agent 的环境变量**：登录 shell 从一个**干净的环境**启动（只保留 HOME、语言、桌面会话、代理等基本变量），再由用户的配置文件补全。这样，从其他工具（IDE、Agent）里启动 Norn 时，那些工具的会话标记和令牌（如 `CLAUDE_CODE_*`、`ORCA_*`）不会泄漏给 Norn 启动的 Agent。
  - Agent 进程里还会注入 `NORN_SOCKET` 和 `NORN_TOKEN_FILE`，`norn hook`（以及以后 M6 的编排）通过它们连回守护进程。
  - 修复了 M0 遗留的一个竞争问题：旧守护进程已经删除 socket 但还没释放锁时启动新守护进程，客户端会一直等待。现在客户端会在短暂等待后重试。
  - 前端提供了开发用的模拟模式（`?mock`），可以在浏览器里预览界面。

### M2 供应商
- 预设库、添加和测试供应商、配置方案、Claude Code 和 Codex 的配置写入器、配置备份和恢复。
- 根据 CLI 的会话记录统计用量，在状态栏显示今日费用。
- **验收**：在两个中转站之间一键切换，新会话使用新的供应商；用户原有配置中的其他字段和注释完全不变；能从备份恢复。
- **状态（2026-12-23）：已完成。** 模块设计见 `docs/modules/providers.md`。验收：端到端集成测试 `crates/nornd/tests/providers.rs` 与真实 `norn` / `nornd` 二进制验收均通过——在两个本地模拟中转站之间一键切换 Claude Code 与 Codex，测试连接和自定义余额查询通过，验证原配置文件中的所有注释、hooks、permissions、MCP 和 projects 字段原样保留；验证单会话配置方案（`--profile`）仅通过环境变量和参数注入且不改写磁盘文件；验证一键从备份逐字节恢复原文件；验证密钥不落入 `norn.db`；验证基于 JSONL 会话记录的增量用量统计与自定义价格表重算。
- 实现与设计不同或做了补充的地方：
  - **JSON / JSONC 保留注释编辑**：新增 `crates/norn-core/src/jsonc_edit.rs` 自研词法级补丁器，直接替换或插入目标字段的字节区间，原样保留 `//`、`/* */` 注释和排版；Codex 的 `config.toml` 按设计采用 `toml_edit`。
  - **密钥存储回退**：正常桌面环境优先使用系统钥匙串（`keyring`）；当设置 `NORN_HOME`（隔离开发 / 测试）或运行环境无系统钥匙串服务时，自动回退到 `$DATA/secrets.json`（`0600` 权限），始终不将明文 Key 写入 SQLite。
  - **用量扫描防阻塞**：增量扫描记录每个 JSONL 文件的 `mtime` 与大小，Codex 解析加入快速关键字预过滤，并在守护进程收到退出信号时于文件间隙立即中断，避免拖慢守护进程退出或重启。
  - **官方订阅账号与多官方账号无痕切换**：新增 `official-oauth` 认证模式和 `crates/norn-core/src/accounts.rs`，为每个官方账号维护独立隔离目录（`CLAUDE_CONFIG_DIR` / `CODEX_HOME`，软链共享 skills/plugins），支持内嵌终端登录、一键导入本机登录态、多个官方账号与多个中转站同时并行运行，以及全局切换时自动回存已刷新的 OAuth token。

### M3 审查
- Diff 视图、逐行批注、发回给 Agent、提交（自动生成说明）、推送、创建 PR。
- **验收**：完整走通“Agent 修改 → 批注 → Agent 根据批注再修改 → 提交 → 创建 PR”的流程。
- **状态（2026-12-24）：已完成。** 模块设计见 `docs/modules/review.md`，Diff 视图选型见 ADR 0002（关闭待定问题 Q3）。验收：端到端测试 `crates/nornd/tests/review.rs` 完整走通“Agent 修改代码 → `notify` 防抖推送 `git.status` → 查看 Diff → 逐行批注 → 发回给运行中的 Agent 会话 → Agent 根据批注修改 → 模型生成提交说明 → 提交 → 推送 → `gh pr create` 创建 PR”全闭环，同时通过批注锚点重定位与失效应对测试。
- 实现与设计不同或做了补充的地方：
  - **Diff 视图选型（ADR 0002）**：采用 Rust 结构化统一 Diff 解析（含未跟踪新文件合成）+ 轻量自研 React 左右对比 / 上下合并视图，在任意单行或 Shift 多行选区下方直接挂载批注卡片与原生输入框，无重型编辑器依赖且中文输入法体验好。
  - **终端多行回传适配**：`review.sendToAgent` 读取 `vt100` 终端的 `bracketed_paste()` 状态，当 Claude Code / Codex 开启了 bracketed paste 时自动使用 `\x1b[200~...\x1b[201~` 包裹多行批注再提交回车，确保整批批注作为单轮完整消息送达。
  - **CI 失败 / PR 评论一键回传**：按设计排在 M3 后半段，留待后续迭代补齐。

### M4 聊天模式
- Claude Code 和 Codex 的结构化模式；统一的消息模型；工具调用的确认界面；终端模式和聊天模式互相切换。
- **验收**：同一个会话在两种模式之间来回切换 3 次，上下文不丢失。

### M5 本地代理
- 透传和统计 → 故障转移和熔断 → 模型映射 → 接口格式转换。
- **验收**：主上游故障时自动切换到备用上游，用户无感知；Claude Code 能通过格式转换使用 OpenAI 兼容的模型完成一次带工具调用的任务。

### M6 编排
- `norn mcp` 编排工具、子 Agent 面板、合并结果。
- **验收**：主 Agent 把一个任务拆成 3 个子任务，并行完成后，把结果合并到一个分支。

### M7 统一管理 MCP、Skills 和提示词
- **验收**：添加一个 MCP 服务器，勾选同步到 Claude Code 和 Codex，在两个 CLI 里都能使用。

### M8 语音和屏幕操作
- **验收**：在 Linux 上按键说话，Agent 收到正确的文字；屏幕操作在演示模式下能正确标出目标位置；敏感操作会弹出确认。

### M9 远程和移动端
- 单独写设计文档后再开工。

---

## 18. 工程规范

- **仓库结构**（初稿）：

```
norn/
├── Cargo.toml                # workspace
├── crates/
│   ├── norn-protocol/        # 协议类型、帧编解码（客户端和守护进程共用）
│   ├── norn-core/            # 领域逻辑：项目、工作区、会话、Git、供应商……
│   ├── nornd/                # 守护进程入口：IPC 服务、事件总线、生命周期
│   ├── norn-cli/             # norn 命令行，也包括 norn-hook、norn mcp
│   └── norn-proxy/           # 本地代理 [M5]
├── apps/
│   └── desktop/              # Tauri 应用
│       ├── src-tauri/        # Rust 桥接层：窗口、托盘、IPC 转发
│       └── src/              # React 前端
├── presets/                  # 供应商预设、模型价格表（JSON 数据）
├── docs/
│   ├── design.md             # 本文档
│   ├── modules/              # 各模块的详细设计
│   ├── decisions/            # 架构决策记录（ADR）
│   └── dependencies.md       # 第三方依赖清单
└── tests/e2e/                # 端到端测试
```

- **测试**：
  - Rust：每个模块都要有单元测试；Git 和配置写入器使用临时目录做集成测试。
  - 协议：录制 / 回放测试。
  - Agent 适配器：用一个**模拟 CLI**（一个按脚本输出的小程序）测试状态检测，不在 CI 里调用真实的模型。
  - 端到端：使用 Tauri 的 WebDriver 支持，或 Playwright。从 M1 开始，覆盖每个里程碑的验收流程。
- **日志**：使用 `tracing`，按天切分文件；默认不记录对话内容和密钥。
- **错误处理**：守护进程里任何一个会话出错，都不能导致整个守护进程崩溃；子任务 panic 要被捕获并上报。
- **代码风格**：Rust 使用 `rustfmt` + `clippy -D warnings`；前端使用 ESLint（或 oxlint）+ Prettier。
- **提交规范**：Conventional Commits（`feat:`、`fix:`、`docs:`……）。

---

## 19. 安全

| 风险 | 措施 |
|---|---|
| 本机其他程序连接守护进程 | Unix socket 权限设为 `0600`，并校验令牌；不开放 TCP 端口（远程功能需要用户手动开启） |
| 密钥泄露 | 密钥存放在系统钥匙串；日志和崩溃报告中自动遮盖类似密钥的字符串 |
| 配置文件被写坏 | 只修改目标字段，写入前备份，原子写入，检测外部修改（第 10.2 节） |
| Agent 执行危险命令 | 由各个 CLI 自己的权限机制负责；Norn 不默认开启 “跳过所有确认” 之类的模式，开启时需要用户明确选择并显示警告 |
| 屏幕操作误操作 | 第 14.2 节的五项安全措施 |
| 供应链攻击 | 依赖版本锁定（`Cargo.lock`、`pnpm-lock.yaml`）；CI 中运行 `cargo deny` 和 `pnpm audit` |
| 自动更新被劫持 | 更新包签名验证（Tauri updater 自带签名机制） |

---

## 20. 性能目标

| 指标 | 目标 |
|---|---|
| 冷启动到界面可交互（守护进程已在运行） | < 1 秒 |
| 冷启动（需要启动守护进程） | < 2 秒 |
| 守护进程空闲内存 | < 50 MB |
| 桌面应用内存（5 个会话） | < 400 MB |
| 终端按键到回显的延迟（本机） | < 16 毫秒 |
| 重新连接时恢复终端屏幕 | < 100 毫秒 |
| 20 个并发会话 | 界面流畅，守护进程 CPU 占用（空闲时）< 2% |

---

## 21. 待定问题

| # | 问题 | 决定时间 |
|---|---|---|
| ~~Q1~~ | ~~正式名称~~ | **已决定：Norn**（见第 0.1 节） |
| ~~Q2~~ | ~~无界面终端状态机选 `vt100` 还是 `alacritty_terminal`~~ | **已决定：vt100**（见 `docs/decisions/0001-terminal-state-vt100.md`） |
| ~~Q3~~ | ~~编辑器选 Monaco 还是 CodeMirror 6（体积、diff 能力、中文输入法支持）~~ | **已决定：M3 使用 Rust 结构化解析 + 轻量自研 React Diff 视图；后续通用编辑按需引入 CodeMirror 6**（见 `docs/decisions/0002-diff-review-view.md`） |
| Q4 | 聊天模式优先对接 ACP，还是各个 CLI 自己的格式 | M4 开工前，调研当时各个 CLI 的支持情况 |
| Q5 | 屏幕操作在 Wayland 下的可行方案 | M8 开工前做技术验证 |
| Q6 | 移动端用 React Native 还是 Flutter，还是先做一个 PWA | M9 |
| Q7 | 项目的开源许可证（如果开源的话） | 第一次公开发布之前 |
