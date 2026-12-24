# M3 模块设计：代码审查闭环（Diff、批注、提交与 PR）

> 对应总设计文档：[docs/design.md](../design.md) 第 8.2～8.3 节、第 17 节（M3）
> 状态：实施中（2026-12-24）

---

## 1. 目标与完整闭环

交付“Agent 修改代码 → 查看 Diff → 逐行批注 → 一键发回给 Agent 修改 → 生成提交说明并提交 → 推送 → 创建 PR”的完整本地工作流：

1. **Git 状态与实时监听**：调用系统 `git --porcelain=v2 --branch -z` 获取分支、ahead/behind 与已暂存 / 未暂存 / 未跟踪 / 冲突文件；使用 `notify` crate 监听活跃工作区，防抖 300ms 后推送 `git.status` 事件。
2. **结构化 Diff 视图**：支持 4 种对比范围（`base` 相对基准分支、`unstaged` 未暂存、`staged` 已暂存、`commit` 某个提交），未跟踪新文件自动合成新增 Diff；前端支持**左右对比**和**上下合并**切换。
3. **逐行批注与锚点重定位**：批注记录文件路径、起止行号、锚点代码片段及其归一化哈希；代码被 Agent 修改后自动重新定位到最新行号，若对应代码已被删除则标记为 `stale`（已失效）。
4. **发回给 Agent**：选择若干批注一键组装成带文件路径、行号、当前代码片段与批注正文的结构化消息，直接发送到目标运行中会话的终端（根据 `vt100` 屏幕状态自动适配 bracketed paste，确保多行内容作为完整一轮提交）。
5. **暂存、提交说明草稿、提交、推送与 PR**：
   - 同仓库 Git 写操作串行排队（per-repo mutex），避免并发锁冲突。
   - 提交说明草稿优先调用当前激活配置方案里的 API 供应商生成 Conventional Commit 说明；未配置可用 API Key 时自动回退为本地启发式草稿，用户均可编辑后提交。
   - 推送支持自动 `-u origin <branch>`；PR 草稿汇集相对基准分支的提交与变更摘要，调用 `gh pr create` 创建 PR 并返回链接。

---

## 2. 数据库迁移 v4（`review_note`）

```sql
CREATE TABLE review_note (
    id           TEXT PRIMARY KEY,
    workspace_id TEXT NOT NULL REFERENCES workspace(id) ON DELETE CASCADE,
    path         TEXT NOT NULL,
    line_start   INTEGER NOT NULL,
    line_end     INTEGER NOT NULL,
    anchor_hash  TEXT NOT NULL,
    anchor_text  TEXT NOT NULL,
    body         TEXT NOT NULL,
    state        TEXT NOT NULL CHECK (state IN ('open', 'sent', 'resolved', 'stale')),
    created_at   INTEGER NOT NULL,
    updated_at   INTEGER NOT NULL
);
CREATE INDEX review_note_workspace ON review_note(workspace_id);
```

---

## 3. 协议方法与事件

新增 RPC 方法：

- `git.status` / `git.diff` / `git.log`
- `git.stage` / `git.unstage`
- `git.commitDraft` / `git.commit` / `git.push`
- `git.prDraft` / `git.prCreate`
- `review.list` / `review.add` / `review.update` / `review.delete` / `review.sendToAgent`

新增事件主题：

- `git.status`（`{ workspaceId }`，工作区文件变化防抖 300ms 推送）
- `review.changed` / `review.removed`
