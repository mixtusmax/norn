# M2 模块设计：供应商、配置方案与用量统计

> 对应总设计文档：[docs/design.md](../design.md) 第 10 节、第 17 节（M2）
> 状态：实施中（2026-12-23）

---

## 1. 目标与边界

M2 交付“供应商与中转站一键切换”以及基于 CLI 会话记录的本地用量统计：

1. **预设库**：内置常见官方 API 与中转站模板（`presets/providers.json`），以及模型价格表（`presets/pricing.json`），随程序编译内置，同时支持在 `$DATA` 目录覆盖。
2. **供应商管理**：新增、编辑、删除、测试连接（验证 Key 和模型并测延迟）、可选的自定义余额查询（URL + JSON 路径提取）。
3. **配置方案（Profile）**：维护一组 `AgentKind -> { providerId, model }` 映射。
   - **全局切换**（默认）：把配置安全写入各 CLI 的配置文件，Norn 内外启动 CLI 都生效。
   - **单会话生效**：启动会话时传入 `profileId`，仅通过环境变量与命令行参数注入，不修改磁盘上的任何配置文件。
4. **安全配置写入与备份恢复**：只修改必要字段，保留用户的其他配置、hooks、MCP、格式和注释；写入前自动备份（每目标路径保留最近 20 份），支持一键恢复；原子写入并检测外部并发修改。
5. **密钥隔离**：API Key 不以明文存入 `norn.db`，而是存放在系统钥匙串（通过 `keyring`）；在隔离模式（`NORN_HOME`）或无钥匙串服务的环境（如无桌面服务器 / CI）中，回退到 `$DATA/secrets.json`（权限 `0600`）。
6. **用量统计**：增量扫描 Claude Code 和 Codex 的本地会话记录（JSONL），按价格表计算费用，在桌面端状态栏实时展示今日费用，并在用量面板提供按模型 / Agent 的统计明细。

不在此里程碑范围内：本地 HTTP 代理（M5）、MCP / Skills 统一同步（M7）。

---

## 2. 预设库与价格表

### 2.1 `presets/providers.json`

每个预设定义：

- `id`：唯一标识，如 `anthropic-official`、`openai-official`、`openrouter`、`anthropic-relay`、`openai-relay`、`deepseek`、`siliconflow`、`zhipu`、`moonshot`
- `name` / `nameZh`：中英文展示名
- `category`：`official` | `relay` | `compatible`
- `apiStyle`：`anthropic` | `openai-responses` | `openai-chat` | `gemini`
- `authStyle`：`official-oauth` | `anthropic-api-key` | `anthropic-auth-token` | `bearer` | `gemini-api-key`

### 2.3 多官方订阅账号隔离（`official-oauth`）

- 支持新增多个 Claude Code / Codex 官方订阅账号（内置预设 `claude-official-account`、`codex-official-account`）。
- 每个官方账号拥有独立的私有目录 `$DATA/accounts/<agent>/<provider_id>`（权限 `0700`）：
  - 通过软链共享主配置目录中的 `skills`、`plugins`、`hooks.json`、`keybindings.json` 等非凭证文件；复制一份清除掉中转变量的基础配置。
  - 支持在 Norn 内嵌终端或 CLI 直接登录（`provider.login` → `claude auth login` / `codex login`）、一键导入本机当前登录态（`provider.importAccount`）、退出登录（`provider.logout`）及运行官方 CLI 状态检测（`provider.test`）。
  - **Norn 内并行运行**：按方案或当前激活方案启动会话时自动注入 `CLAUDE_CONFIG_DIR` / `CODEX_HOME` 并清除中转环境变量，可同时并行运行多个官方账号与多个中转站。
  - **全局无痕切换**：`profile.apply` 切到官方账号时自动清除中转字段，并在覆盖主目录凭证前先把上一个官方账号已刷新的 OAuth token 回存到原账号目录（同时备份主目录凭证），保证外部终端也能直接无痕切换、不丢 refresh token。
  - 用量扫描器同时覆盖所有隔离账号目录下的 JSONL 会话记录。
- `baseUrl`：默认接口地址（官方默认可留空或填标准地址）
- `models`：推荐模型列表
- `supportedAgents`：支持的 Agent（`claude-code`、`codex`）
- `notes` / `notesZh`：简短说明（例如是否填写中转站地址）

### 2.2 `presets/pricing.json`

模型价格按每百万 token 的美元价格存储（内部计算转换为微美元整数 `cost_micros`，1 USD = 1,000,000 micros，避免浮点误差）：

- `model`：精确名或前缀匹配模式（例如 `claude-sonnet-4-5`、`gpt-5`、`o3`）
- `inputPerMillion`：普通输入单价（USD / 1M）
- `outputPerMillion`：输出单价（USD / 1M）
- `cacheReadPerMillion`：缓存读取单价（USD / 1M）
- `cacheWritePerMillion`：缓存写入单价（USD / 1M）

用户可通过 RPC `pricing.save` 或编辑 `$DATA/pricing.json` 覆盖任意模型单价。

---

## 3. 数据存储与密钥管理

### 3.1 SQLite 迁移 v3

在 `crates/norn-core/src/db.rs` 中追加迁移 v3：

- `provider`：`id`, `name`, `preset_id`, `api_style`, `auth_style`, `base_url`, `secret_ref`, `models_json`, `default_model`, `balance_query_json`, `extra_json`, `created_at`, `updated_at`
- `profile`：`id`, `name`, `mapping_json`, `is_active`, `created_at`, `updated_at`
- `config_backup`：`id`, `agent`, `target_path`, `content` (BLOB), `sha256`, `reason`, `created_at`
- `usage_event`：`id`, `ts`, `session_id`, `agent`, `provider_id`, `model`, `input_tokens`, `output_tokens`, `cache_read_tokens`, `cache_write_tokens`, `cost_micros`, `source`, `dedup_key` (UNIQUE)
- `usage_cursor`：`file_path` (PRIMARY KEY), `agent`, `mtime_ms`, `file_size`, `updated_at`
- `session` 表追加可选列 `profile_id TEXT`（记录会话使用的单会话配置方案）

### 3.2 `SecretStore`

- 对外只以 `secret_ref`（形如 `provider:<ulid>`）引用密钥，任何 RPC 列表接口绝不回传明文 Key，仅返回 `hasKey: bool` 和脱敏预览 `keyHint`（例如 `sk-ant-...a9f2`，仅保留前后极少字符且长度足够时才显示）。
- 后端选择：
  1. 若设置了 `NORN_HOME`（开发隔离 / 测试环境），使用 `$DATA/secrets.json`（`0600`），避免污染用户的系统钥匙串。
  2. 否则优先使用 `keyring` crate（Linux Secret Service / macOS Keychain / Windows Credential Manager）；若运行时环境无可用钥匙串服务，记录警告并回退到 `$DATA/secrets.json`（`0600`）。

---

## 4. 安全配置写入器（ConfigWriter）

遵守总设计文档 10.2 节的六条安全规则：

### 4.1 通用安全流程

1. 读取目标文件原始字节，计算 `sha256` 和 `mtime`。
2. 在内存中执行**最小字段编辑**（不反序列化重写整文件）。
3. 写入前把原始字节存入 `config_backup` 表（若目标文件原本不存在则记录空标记 `existed = false`），同一 `target_path` 仅保留最近 20 份。
4. 再次校验磁盘上目标文件的 `sha256`；若已被外部程序修改，则重新读取并在最新内容上重做最小编辑（最多重试 3 次），避免覆盖外部改动。
5. 同目录下创建临时文件（保持原文件权限；若原文件不存在则设为 `0600`）→ 写入 → `fsync` → `rename` 原子替换。

### 4.2 Claude Code 写入器

- 目标文件：`$CLAUDE_CONFIG_DIR/settings.json`，未设置时为 `~/.claude/settings.json`。
- 编辑引擎：`jsonc_edit`（自研词法级 JSON / JSONC 补丁器），原样保留所有注释（`//`、`/* */`）、缩进、尾逗号以及未涉及的键（`hooks`、`permissions`、`mcpServers`、`statusLine`、`env` 内其他变量等）。
- 修改字段：
  - `env.ANTHROPIC_BASE_URL`：自定义地址时写入；切换回官方默认且无自定义地址时删除。
  - 认证键：按 `authStyle` 写入 `env.ANTHROPIC_AUTH_TOKEN` 或 `env.ANTHROPIC_API_KEY`，并移除另一键避免冲突；若供应商未配置 Key（例如使用外部登录态），保留不动或按明确选择处理。
  - 顶层 `model`：配置方案指定了模型时写入，未指定时移除。
- 明文提示：由于 Claude Code 配置文件写入 Key 属于明文落地，在返回结果的 `warnings` 中明确提示用户，并确保新建文件权限为 `0600`。
- 单会话模式：不修改 `settings.json`，直接给子进程注入 `ANTHROPIC_BASE_URL`、`ANTHROPIC_AUTH_TOKEN` / `ANTHROPIC_API_KEY`，若指定模型则追加 `--model <model>`。

### 4.3 Codex 写入器

- 目标文件：`$CODEX_HOME/config.toml`（默认 `~/.codex/config.toml`），以及需要时 `$CODEX_HOME/auth.json`（默认 `~/.codex/auth.json`）。
- 编辑引擎：`toml_edit`（保留注释、排版、`[projects.*]`、`[mcp_servers.*]`、`[hooks.*]`、`notify` 等一切已有内容）+ `jsonc_edit`（编辑 `auth.json`）。
- 切换规则：
  - **官方 OpenAI**（无自定义 `baseUrl`）：设置 `model_provider = "openai"`（或移除自定义 provider 指向），设置 `model = "<model>"`，若配置了 API Key 则写入 `auth.json` 的 `OPENAI_API_KEY`。
  - **中转站 / 自定义兼容供应商**：在 `config.toml` 中维护 `[model_providers.norn]` 表，只更新 `name`、`base_url`、`wire_api`（`"responses"` 或 `"chat"`）、`requires_openai_auth = false`、`experimental_bearer_token`（当提供 Key 时）；顶层设置 `model_provider = "norn"` 和 `model = "<model>"`。
- 单会话模式：不修改磁盘文件，通过 `-c model="..."`、`-c model_provider="norn"`、`-c model_providers.norn.name="..."`、`-c model_providers.norn.base_url="..."`、`-c model_providers.norn.wire_api="..."`、`-c model_providers.norn.env_key="NORN_CODEX_API_KEY"` 及进程环境变量 `NORN_CODEX_API_KEY` 注入。

---

## 5. 连接测试与自定义余额查询

- **`provider.test`**：使用 `reqwest`（`rustls-tls`）向目标地址发送最小请求（超时 15 秒）：
  - `anthropic`：`POST <base>/v1/messages`（自动去重 `/v1`），`max_tokens: 1`，按 `authStyle` 附带 `x-api-key` 或 `Authorization: Bearer` 与 `anthropic-version: 2023-06-01`。
  - `openai-chat`：`POST <base>/v1/chat/completions`（自动去重 `/v1`），`max_tokens: 1`。
  - `openai-responses`：`POST <base>/v1/responses`（自动去重 `/v1`），`max_output_tokens: 16`。
  - `gemini`：`POST <base>/v1beta/models/<model>:generateContent`。
  - 返回 `{ ok, latencyMs, httpStatus, message, model }`，日志与错误消息中自动脱敏，不输出 Key。
- **`provider.balance`**：当供应商配置了 `balanceQuery`（`url`, `method`, `jsonPath`, `unit`, `divisor`, `extraHeaders`）时，携带供应商 Key（支持 `{{apiKey}}` 模板或默认 Bearer header）请求并按点分路径（如 `data.total_available`）提取数值返回。

---

## 6. 用量扫描器（Transcript Scanner）

- 扫描目录：
  - Claude Code：`$CLAUDE_CONFIG_DIR/projects/*/*.jsonl`（默认 `~/.claude/projects/*/*.jsonl`）
  - Codex：`$CODEX_HOME/sessions/*/*/*/*.jsonl`（默认 `~/.codex/sessions/*/*/*/*.jsonl`）
- 增量机制：记录每个文件的 `mtime_ms` 与 `file_size` 到 `usage_cursor` 表；仅当文件新增或大小变化时重新解析，并用 `dedup_key` 幂等写入 `usage_event`（`INSERT OR REPLACE` / `ON CONFLICT DO UPDATE`），确保绝不重复计费。
- 解析规则：
  - **Claude Code**：读取 `type == "assistant"` 且包含 `message.usage` 的行，跳过 `model == "<synthetic>"`；按 `(sessionId, requestId || message.id)` 去重并保留最终 usage（`input_tokens`, `output_tokens`, `cache_read_input_tokens`, `cache_creation_input_tokens`）。
  - **Codex**：追踪 `turn_context` 中的 `payload.model`；读取 `event_msg` 且 `payload.type == "token_count"` 的事件，按 `total_token_usage` 的增量计算单轮用量（且非缓存输入 = `input_tokens - cached_input_tokens`，防止对缓存 token 重复按全价计费）。
- 守护进程启动时后台扫描一次，之后每 30 秒增量刷新，变化时推送 `usage.updated` 事件。

---

## 7. 协议方法与事件

新增 RPC 方法（不破坏协议 v1 向后兼容）：

- `provider.presets`：返回内置预设列表
- `provider.list` / `provider.save` / `provider.delete` / `provider.test` / `provider.balance`
- `profile.list` / `profile.save` / `profile.delete` / `profile.apply`
- `backup.list` / `backup.restore`
- `usage.summary` / `usage.refresh`
- `pricing.list` / `pricing.save`

新增事件主题：

- `provider.changed` / `provider.removed`
- `profile.changed` / `profile.removed`
- `usage.updated`
