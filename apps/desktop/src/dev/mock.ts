// Dev-only UI preview: open the Vite dev server with `?mock` in any browser.
// Fakes the Tauri host and the daemon with sample data so the UI can be
// checked without running the app. Never active in production builds.

import type { ConfigBackup, ModelPrice, Profile, Provider, ProviderPreset, ReviewNote } from "../lib/norn";

type Callback = (payload: unknown) => void;

interface MockWindow {
  __TAURI_INTERNALS__?: unknown;
  __TAURI_EVENT_PLUGIN_INTERNALS__?: unknown;
}

const now = Date.now();
const min = 60_000;
const home = "/home/you/code";

const projects = [
  { id: "P1", name: "norn", rootPath: `${home}/norn`, isGit: true, defaultBranch: "main", createdAtMs: now - 90 * min },
  { id: "P2", name: "website", rootPath: `${home}/website`, isGit: true, defaultBranch: "main", createdAtMs: now - 80 * min },
];
const ws = (id: string, projectId: string, name: string, kind: "main" | "worktree", branch: string, path: string) => ({
  id,
  projectId,
  name,
  path,
  kind,
  branch,
  baseRef: kind === "worktree" ? "main" : null,
  state: "active",
  createdAtMs: now - 60 * min,
});
const workspaces = [
  ws("W1", "P1", "norn", "main", "main", `${home}/norn`),
  ws("W2", "P1", "fix-login", "worktree", "norn/fix-login", `${home}/.norn-worktrees/norn/fix-login`),
  ws("W3", "P1", "proxy-failover", "worktree", "norn/proxy-failover", `${home}/.norn-worktrees/norn/proxy-failover`),
  ws("W4", "P2", "website", "main", "main", `${home}/website`),
];
let nextTerminal = 10;
const session = (
  id: string,
  workspaceId: string,
  agent: string,
  title: string,
  status: string,
  detail: string | null = null,
) => ({
  id,
  workspaceId,
  agent,
  title,
  status,
  statusSource: "hook",
  statusDetail: detail,
  terminalId: status === "exited" ? 9 : nextTerminal++,
  agentSessionRef: agent === "shell" ? null : "abc",
  exitCode: status === "exited" ? 0 : null,
  createdAtMs: now - 30 * min + nextTerminal * 1000,
  endedAtMs: status === "exited" ? now - min : null,
});
const sessions = [
  session("S1", "W2", "claude-code", "Claude Code", "waiting_input", "Claude needs your permission to use Bash"),
  session("S2", "W2", "shell", "Shell", "idle"),
  session("S3", "W3", "codex", "Codex", "working"),
  session("S4", "W3", "claude-code", "Claude Code", "exited"),
  session("S5", "W1", "claude-code", "Claude Code", "idle"),
];
const agents = [
  { kind: "claude-code", displayName: "Claude Code", installed: true, path: "/usr/local/bin/claude", version: "2.1.332 (Claude Code)", statusHooks: true },
  { kind: "codex", displayName: "Codex", installed: true, path: "/usr/local/bin/codex", version: "codex-cli 0.160.0", statusHooks: true },
  { kind: "shell", displayName: "Shell", installed: true, path: "/usr/bin/zsh", version: null, statusHooks: false },
];
const settings: Record<string, unknown> = {};

const presets: ProviderPreset[] = [
  { id: "claude-official-account", name: "Claude Official Account (OAuth)", nameZh: "Claude 官方订阅账号", category: "official", apiStyle: "anthropic", authStyle: "official-oauth", baseUrl: "https://api.anthropic.com", models: ["claude-opus-4-6", "claude-sonnet-4-5"], supportedAgents: ["claude-code"], notes: "Isolated Claude OAuth", notesZh: "独立 Claude 官方订阅账号" },
  { id: "codex-official-account", name: "Codex Official Account (OAuth)", nameZh: "Codex 官方订阅账号", category: "official", apiStyle: "openai-responses", authStyle: "official-oauth", baseUrl: "https://api.openai.com/v1", models: ["gpt-5.3-codex", "o3"], supportedAgents: ["codex"], notes: "Isolated Codex OAuth", notesZh: "独立 Codex 官方订阅账号" },
  { id: "anthropic-official", name: "Anthropic (Official)", nameZh: "Anthropic 官方", category: "official", apiStyle: "anthropic", authStyle: "anthropic-api-key", baseUrl: "https://api.anthropic.com", models: ["claude-opus-4-6", "claude-sonnet-4-5"], supportedAgents: ["claude-code"], notes: "Official API", notesZh: "Anthropic 官方 API" },
  { id: "anthropic-relay", name: "Anthropic Relay (Custom)", nameZh: "Anthropic 兼容中转站", category: "relay", apiStyle: "anthropic", authStyle: "anthropic-auth-token", baseUrl: "", models: ["claude-sonnet-4-5", "claude-opus-4-6"], supportedAgents: ["claude-code"], notes: "Custom relay", notesZh: "填写中转站地址和令牌" },
  { id: "openai-official", name: "OpenAI (Official)", nameZh: "OpenAI 官方", category: "official", apiStyle: "openai-responses", authStyle: "bearer", baseUrl: "https://api.openai.com/v1", models: ["gpt-5.3-codex", "o3"], supportedAgents: ["codex"], notes: "Official API", notesZh: "OpenAI 官方 API" },
  { id: "openai-responses-relay", name: "OpenAI Responses Relay", nameZh: "OpenAI Responses 中转站", category: "relay", apiStyle: "openai-responses", authStyle: "bearer", baseUrl: "", models: ["gpt-5.3-codex", "gpt-5.2-codex"], supportedAgents: ["codex"], notes: "Custom Codex relay", notesZh: "Codex 中转站" },
];

const providers: Provider[] = [
  { id: "PRV_OA1", name: "Claude Official (Personal)", presetId: "claude-official-account", apiStyle: "anthropic", authStyle: "official-oauth", baseUrl: "https://api.anthropic.com", hasKey: false, keyHint: null, accountDir: "/home/you/.local/share/norn/accounts/claude-code/PRV_OA1", accountLoggedIn: true, accountLabel: "alice@example.com", models: ["claude-opus-4-6", "claude-sonnet-4-5"], defaultModel: "claude-opus-4-6", balanceQuery: null, createdAtMs: now - 60 * min, updatedAtMs: now - 60 * min },
  { id: "PRV_OA2", name: "Claude Official (Work)", presetId: "claude-official-account", apiStyle: "anthropic", authStyle: "official-oauth", baseUrl: "https://api.anthropic.com", hasKey: false, keyHint: null, accountDir: "/home/you/.local/share/norn/accounts/claude-code/PRV_OA2", accountLoggedIn: true, accountLabel: "alice@company.example", models: ["claude-sonnet-4-5", "claude-opus-4-6"], defaultModel: "claude-sonnet-4-5", balanceQuery: null, createdAtMs: now - 55 * min, updatedAtMs: now - 55 * min },
  { id: "PRV1", name: "Relay A (Claude)", presetId: "anthropic-relay", apiStyle: "anthropic", authStyle: "anthropic-auth-token", baseUrl: "https://relay-a.example", hasKey: true, keyHint: "sk-rel...a1b2", accountLoggedIn: false, models: ["claude-sonnet-4-5", "claude-opus-4-6"], defaultModel: "claude-sonnet-4-5", balanceQuery: { url: "https://relay-a.example/v1/balance", jsonPath: "data.available", unit: "USD" }, createdAtMs: now - 50 * min, updatedAtMs: now - 50 * min },
  { id: "PRV2", name: "Relay B (Claude)", presetId: "anthropic-relay", apiStyle: "anthropic", authStyle: "anthropic-auth-token", baseUrl: "https://relay-b.example", hasKey: true, keyHint: "sk-rel...c3d4", accountLoggedIn: false, models: ["claude-opus-4-6", "claude-sonnet-4-5"], defaultModel: "claude-opus-4-6", balanceQuery: null, createdAtMs: now - 40 * min, updatedAtMs: now - 40 * min },
  { id: "PRV3", name: "Codex Official (Plus)", presetId: "codex-official-account", apiStyle: "openai-responses", authStyle: "official-oauth", baseUrl: "https://api.openai.com/v1", hasKey: false, keyHint: null, accountDir: "/home/you/.local/share/norn/accounts/codex/PRV3", accountLoggedIn: true, accountLabel: "alice@example.com", models: ["gpt-5.3-codex", "o3"], defaultModel: "gpt-5.3-codex", balanceQuery: null, createdAtMs: now - 40 * min, updatedAtMs: now - 40 * min },
];

const profiles: Profile[] = [
  { id: "PROF1", name: "Work Relay A", mapping: { "claude-code": { providerId: "PRV1", model: "claude-sonnet-4-5" }, codex: { providerId: "PRV3", model: "gpt-5.3-codex" } }, isActive: true, createdAtMs: now - 30 * min, updatedAtMs: now - 10 * min },
  { id: "PROF2", name: "Backup Relay B", mapping: { "claude-code": { providerId: "PRV2", model: "claude-opus-4-6" } }, isActive: false, createdAtMs: now - 20 * min, updatedAtMs: now - 20 * min },
];

const backups: ConfigBackup[] = [
  { id: "BAK1", agent: "claude-code", targetPath: "/home/you/.claude/settings.json", existed: true, sha256: "deadbeef", sizeBytes: 248, reason: 'apply profile "Work Relay A"', createdAtMs: now - 10 * min, content: '{\n  // Personal settings\n  "env": {\n    "DISABLE_AUTOUPDATER": "1"\n  }\n}\n' },
  { id: "BAK2", agent: "codex", targetPath: "/home/you/.codex/config.toml", existed: true, sha256: "cafebabe", sizeBytes: 180, reason: 'apply profile "Work Relay A"', createdAtMs: now - 10 * min, content: '# Codex settings\nsandbox_mode = "workspace-write"\n' },
];

const usage = {
  todayCostMicros: 1_845_000,
  todayTokens: 325_400,
  periodDays: 7,
  periodCostMicros: 12_430_000,
  periodTokens: 2_410_000,
  byAgent: [
    { key: "claude-code", inputTokens: 820_000, outputTokens: 240_000, cacheReadTokens: 980_000, cacheWriteTokens: 110_000, costMicros: 8_910_000, requests: 94 },
    { key: "codex", inputTokens: 180_000, outputTokens: 80_000, cacheReadTokens: 0, cacheWriteTokens: 0, costMicros: 3_520_000, requests: 41 },
  ],
  byModel: [
    { key: "claude-sonnet-4-5", inputTokens: 820_000, outputTokens: 240_000, cacheReadTokens: 980_000, cacheWriteTokens: 110_000, costMicros: 8_910_000, requests: 94 },
    { key: "gpt-5.3-codex", inputTokens: 180_000, outputTokens: 80_000, cacheReadTokens: 0, cacheWriteTokens: 0, costMicros: 3_520_000, requests: 41 },
  ],
  unpricedModels: [],
  lastScannedMs: now - 15_000,
};

let pricing: ModelPrice[] = [
  { model: "claude-opus-4", inputPerMillion: 15, outputPerMillion: 75, cacheReadPerMillion: 1.5, cacheWritePerMillion: 18.75 },
  { model: "claude-sonnet-4", inputPerMillion: 3, outputPerMillion: 15, cacheReadPerMillion: 0.3, cacheWritePerMillion: 3.75 },
  { model: "gpt-5", inputPerMillion: 1.25, outputPerMillion: 10, cacheReadPerMillion: 0.125, cacheWritePerMillion: 0 },
];

const reviewNotes: ReviewNote[] = [
  {
    id: "RN1",
    workspaceId: "W2",
    path: "src/auth/redirect.ts",
    lineStart: 14,
    lineEnd: 16,
    anchorHash: "abc",
    anchorText: "if (next.startsWith('/')) return next;",
    body: "Also reject protocol-relative URLs like `//evil.example`.",
    state: "open",
    createdAtMs: now - 5 * min,
    updatedAtMs: now - 5 * min,
  },
];

const screens: Record<string, string> = {
  "claude-code": [
    "\x1b[38;5;173m ▐▛███▜▌\x1b[0m   \x1b[1mClaude Code\x1b[0m",
    "\x1b[38;5;173m▝▜█████▛▘\x1b[0m  Opus 5.5 · ~/code/.norn-worktrees/norn/fix-login",
    "",
    "\x1b[1m>\x1b[0m Fix the login redirect loop and add a test",
    "",
    "\x1b[32m●\x1b[0m I'll start by finding where the redirect happens.",
    "",
    "\x1b[32m●\x1b[0m \x1b[1mSearch\x1b[0m(pattern: \"redirect\", path: \"src/auth\")",
    "  ⎿  Found 4 files",
    "",
    "\x1b[33m●\x1b[0m \x1b[1mBash\x1b[0m(pnpm test auth)",
    "",
    "\x1b[2m────────────────────────────────────────────────────────────\x1b[0m",
    " Do you want to proceed?",
    " \x1b[36m❯ 1. Yes\x1b[0m",
    "   2. Yes, and don't ask again for pnpm test",
    "   3. No, and tell Claude what to do differently",
  ].join("\r\n"),
  codex: [
    "\x1b[1m>_ OpenAI Codex\x1b[0m (v0.160.0)",
    "",
    "\x1b[2muser\x1b[0m",
    "Add circuit breaking to the proxy failover",
    "",
    "\x1b[35mthinking\x1b[0m",
    "Looking at crates/norn-proxy/src/failover.rs …",
    "",
    "\x1b[1m• Running\x1b[0m cargo test -p norn-proxy",
    "  \x1b[32mtest\x1b[0m failover::trips_after_errors ... \x1b[32mok\x1b[0m",
  ].join("\r\n"),
  shell: [
    "\x1b[32myou@workstation\x1b[0m:\x1b[34m~/code/.norn-worktrees/norn/fix-login\x1b[0m (norn/fix-login)",
    "$ git status --short",
    " M src/auth/redirect.ts",
    "?? src/auth/redirect.test.ts",
    "$ ",
  ].join("\r\n"),
};

export function installMock() {
  const callbacks = new Map<number, Callback>();
  const listeners: { event: string; handler: number }[] = [];
  let nextId = 1;

  const emit = (event: string, payload: unknown) => {
    for (const l of listeners.filter((l) => l.event === event)) callbacks.get(l.handler)?.({ event, payload, id: 0 });
  };
  const changed = (s: (typeof sessions)[number]) => emit("norn://event", { seq: 0, topic: "session.changed", data: s });

  const rpc = (method: string, params: Record<string, unknown>): unknown => {
    switch (method) {
      case "daemon.info":
        return { version: "0.1.0", protocol: 1, pid: 4242, startedAtMs: now - 42 * min, uptimeMs: 42 * min, clients: 2, dataDir: "/home/you/.local/share/norn", socketPath: "/run/user/1000/norn/nornd.sock" };
      case "settings.get":
        return params.key ? (settings[params.key as string] ?? null) : settings;
      case "settings.set":
        settings[params.key as string] = params.value;
        emit("norn://event", { seq: 0, topic: "settings.changed", data: params });
        return null;
      case "agent.list":
        return agents;
      case "project.list":
        return projects;
      case "workspace.list":
        return workspaces;
      case "session.list":
        return sessions;
      case "session.start": {
        const agent = params.agent as string;
        const s = session(`S${nextTerminal}`, params.workspaceId as string, agent, agents.find((a) => a.kind === agent)?.displayName ?? agent, "idle");
        sessions.push(s);
        setTimeout(() => changed(s), 0);
        return s;
      }
      case "session.stop": {
        const s = sessions.find((x) => x.id === params.id);
        if (s) {
          s.status = "exited";
          s.exitCode = 0;
          changed(s);
        }
        return null;
      }
      case "session.remove": {
        const i = sessions.findIndex((x) => x.id === params.id);
        if (i >= 0) sessions.splice(i, 1);
        emit("norn://event", { seq: 0, topic: "session.removed", data: { id: params.id } });
        return null;
      }
      case "provider.presets":
        return presets;
      case "provider.list":
        return providers;
      case "provider.save": {
        const id = (params.id as string | undefined) ?? `PRV${nextTerminal++}`;
        const existingIdx = providers.findIndex((p) => p.id === id);
        const existing = existingIdx >= 0 ? providers[existingIdx] : undefined;
        const rec: Provider = {
          id,
          name: params.name as string,
          presetId: (params.presetId as string | undefined) ?? null,
          apiStyle: params.apiStyle as Provider["apiStyle"],
          authStyle: params.authStyle as Provider["authStyle"],
          baseUrl: (params.baseUrl as string) ?? "",
          hasKey: Boolean(params.apiKey) || Boolean(existing?.hasKey && !params.clearKey),
          keyHint: params.apiKey ? "sk-new...9999" : !params.clearKey ? (existing?.keyHint ?? null) : null,
          accountLoggedIn: existing?.accountLoggedIn ?? false,
          ...(existing?.accountDir ? { accountDir: existing.accountDir } : {}),
          ...(existing?.accountLabel ? { accountLabel: existing.accountLabel } : {}),
          models: (params.models as string[]) ?? [],
          defaultModel: (params.defaultModel as string | undefined) ?? null,
          balanceQuery: (params.balanceQuery as Provider["balanceQuery"]) ?? null,
          createdAtMs: existing?.createdAtMs ?? now,
          updatedAtMs: now,
        };
        if (existingIdx >= 0) providers[existingIdx] = rec;
        else providers.push(rec);
        emit("norn://event", { seq: 0, topic: "provider.changed", data: rec });
        return rec;
      }
      case "provider.delete": {
        const i = providers.findIndex((p) => p.id === params.id);
        if (i >= 0) providers.splice(i, 1);
        emit("norn://event", { seq: 0, topic: "provider.removed", data: { id: params.id } });
        return null;
      }
      case "provider.test":
        return { ok: true, latencyMs: 142, httpStatus: 200, model: (params.model as string) || "claude-sonnet-4-5", message: "OK (142 ms)" };
      case "provider.balance":
        return { ok: true, rawValue: 42.5, formatted: "$42.50", unit: "USD", message: "$42.50", checkedAtMs: now };
      case "provider.login":
        return { terminalId: 10, accountDir: "/home/you/.local/share/norn/accounts/claude-code/mock", command: "claude auth login" };
      case "provider.importAccount": {
        const p = providers.find((x) => x.id === params.id);
        if (p) {
          p.accountLoggedIn = true;
          p.accountLabel = "imported@example.com";
          emit("norn://event", { seq: 0, topic: "provider.changed", data: { ...p } });
        }
        return p;
      }
      case "provider.logout": {
        const p = providers.find((x) => x.id === params.id);
        if (p) {
          p.accountLoggedIn = false;
          delete p.accountLabel;
          emit("norn://event", { seq: 0, topic: "provider.changed", data: { ...p } });
        }
        return p;
      }
      case "profile.list":
        return profiles;
      case "profile.save": {
        const id = (params.id as string | undefined) ?? `PROF${nextTerminal++}`;
        const idx = profiles.findIndex((p) => p.id === id);
        const existing = idx >= 0 ? profiles[idx] : undefined;
        const rec: Profile = {
          id,
          name: params.name as string,
          mapping: params.mapping as Profile["mapping"],
          isActive: existing?.isActive ?? false,
          createdAtMs: existing?.createdAtMs ?? now,
          updatedAtMs: now,
        };
        if (idx >= 0) profiles[idx] = rec;
        else profiles.push(rec);
        emit("norn://event", { seq: 0, topic: "profile.changed", data: rec });
        return rec;
      }
      case "profile.delete": {
        const i = profiles.findIndex((p) => p.id === params.id);
        if (i >= 0) profiles.splice(i, 1);
        emit("norn://event", { seq: 0, topic: "profile.removed", data: { id: params.id } });
        return null;
      }
      case "profile.apply": {
        for (const p of profiles) {
          p.isActive = p.id === params.id;
          emit("norn://event", { seq: 0, topic: "profile.changed", data: { ...p } });
        }
        return {
          profileId: params.id,
          writtenFiles: [{ agent: "claude-code", path: "/home/you/.claude/settings.json", backupId: "BAK1", wrotePlaintextKey: true }],
          warnings: ["Claude Code reads credentials from /home/you/.claude/settings.json (0600 permissions)."],
        };
      }
      case "backup.list":
        return backups;
      case "backup.restore":
        return { restoredPath: "/home/you/.claude/settings.json", safetyBackupId: "BAK_SAFE" };
      case "usage.summary":
      case "usage.refresh":
        return { ...usage, periodDays: (params.days as number | undefined) ?? 7 };
      case "pricing.list":
        return pricing;
      case "pricing.save":
        pricing = params.prices as typeof pricing;
        return pricing;
      case "git.status":
        return {
          workspaceId: params.workspaceId,
          isGit: true,
          branch: "norn/fix-login",
          upstream: "origin/norn/fix-login",
          ahead: 1,
          behind: 0,
          staged: [],
          unstaged: [{ path: "src/auth/redirect.ts", oldPath: null, kind: "modified" }],
          untracked: [{ path: "src/auth/redirect.test.ts", oldPath: null, kind: "untracked" }],
          conflicted: [],
          dirty: true,
        };
      case "git.diff":
        return {
          workspaceId: params.workspaceId,
          scope: params.scope ?? "base",
          baseRef: "main",
          commit: null,
          totalAdditions: 5,
          totalDeletions: 1,
          files: [
            {
              path: "src/auth/redirect.ts",
              oldPath: null,
              status: "modified",
              binary: false,
              additions: 3,
              deletions: 1,
              hunks: [
                {
                  header: "@@ -12,4 +12,6 @@ export function safeRedirect(next?: string)",
                  oldStart: 12,
                  oldLines: 4,
                  newStart: 12,
                  newLines: 6,
                  lines: [
                    { kind: "context", oldLine: 12, newLine: 12, content: "export function safeRedirect(next?: string) {" },
                    { kind: "del", oldLine: 13, newLine: null, content: "  return next ?? '/';" },
                    { kind: "add", oldLine: null, newLine: 13, content: "  if (!next) return '/';" },
                    { kind: "add", oldLine: null, newLine: 14, content: "  if (next.startsWith('/')) return next;" },
                    { kind: "add", oldLine: null, newLine: 15, content: "  return '/';" },
                    { kind: "context", oldLine: 14, newLine: 16, content: "}" },
                  ],
                },
              ],
            },
          ],
        };
      case "git.log":
        return [{ hash: "abcdef123456", shortHash: "abcdef1", subject: "fix: avoid open login redirect", author: "You", timestampMs: now - 15 * min }];
      case "git.stage":
      case "git.unstage":
        return rpc("git.status", params);
      case "git.commitDraft":
        return { message: "fix(auth): prevent open redirect in login flow", generatedBy: "heuristic", providerName: null };
      case "git.commit":
        return { hash: "1234567890ab", shortHash: "1234567", subject: String(params.message ?? "").split("\n")[0] };
      case "git.push":
        return { remote: "origin", branch: "norn/fix-login", output: "Everything up-to-date" };
      case "git.prDraft":
        return { title: "fix(auth): prevent open redirect in login flow", body: "## Summary\n\n- Guard login redirect target\n", baseBranch: "main", headBranch: "norn/fix-login", ghInstalled: true, generatedBy: "heuristic" };
      case "git.prCreate":
        return { url: "https://github.com/example/repo/pull/42", output: "https://github.com/example/repo/pull/42" };
      case "review.list":
        return reviewNotes.filter((n) => n.workspaceId === params.workspaceId && (params.includeResolved || n.state !== "resolved"));
      case "review.add": {
        const note: ReviewNote = {
          id: `RN${nextTerminal++}`,
          workspaceId: params.workspaceId as string,
          path: params.path as string,
          lineStart: params.lineStart as number,
          lineEnd: params.lineEnd as number,
          anchorHash: "h",
          anchorText: "",
          body: params.body as string,
          state: "open",
          createdAtMs: now,
          updatedAtMs: now,
        };
        reviewNotes.push(note);
        emit("norn://event", { seq: 0, topic: "review.changed", data: note });
        return note;
      }
      case "review.update": {
        const n = reviewNotes.find((x) => x.id === params.id);
        if (n) {
          if (params.body) n.body = params.body as string;
          if (params.state) n.state = params.state as ReviewNote["state"];
          emit("norn://event", { seq: 0, topic: "review.changed", data: n });
        }
        return n;
      }
      case "review.delete": {
        const i = reviewNotes.findIndex((x) => x.id === params.id);
        const removed = i >= 0 ? reviewNotes.splice(i, 1)[0] : undefined;
        emit("norn://event", { seq: 0, topic: "review.removed", data: { id: params.id, workspaceId: removed?.workspaceId } });
        return null;
      }
      case "review.sendToAgent": {
        const ids = (params.noteIds as string[]) ?? [];
        for (const n of reviewNotes) {
          if (ids.includes(n.id)) n.state = "sent";
        }
        return { sessionId: params.sessionId, sentNoteIds: ids, promptPreview: "" };
      }
      default:
        return null;
    }
  };

  const invoke = async (cmd: string, args: Record<string, unknown> = {}): Promise<unknown> => {
    switch (cmd) {
      case "connection_state":
        return { state: "connected", info: rpc("daemon.info", {}), startedDaemon: false };
      case "rpc":
        return rpc(args.method as string, (args.params ?? {}) as Record<string, unknown>);
      case "terminal_attach": {
        const s = sessions.find((x) => x.terminalId === args.terminalId);
        const text = `\x1bc${screens[s?.agent ?? "shell"] ?? ""}`;
        const channel = args.onData as { id: number };
        setTimeout(() => callbacks.get(channel.id)?.({ message: new TextEncoder().encode(text).buffer, index: 0 }), 50);
        return { terminalId: args.terminalId, cols: args.cols, rows: args.rows, exited: s?.status === "exited" };
      }
      case "plugin:event|listen": {
        listeners.push({ event: args.event as string, handler: args.handler as number });
        return nextId++;
      }
      case "plugin:notification|is_permission_granted":
        return true;
      case "plugin:dialog|open":
        return `${home}/new-project`;
      case "plugin:dialog|confirm":
      case "plugin:dialog|message":
        return true;
      default:
        return null;
    }
  };

  const w = window as MockWindow;
  w.__TAURI_INTERNALS__ = {
    transformCallback: (cb: Callback) => {
      const id = nextId++;
      callbacks.set(id, cb);
      return id;
    },
    unregisterCallback: (id: number) => callbacks.delete(id),
    invoke,
    convertFileSrc: (p: string) => p,
    metadata: { currentWindow: { label: "main" }, currentWebview: { windowLabel: "main", label: "main" } },
  };
  w.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };

  // Demo: a status change a few seconds in, to see dots and banners update.
  setTimeout(() => {
    const s = sessions.find((x) => x.id === "S3");
    if (s) {
      s.status = "waiting_input";
      s.statusDetail = "Codex asks for approval";
      changed(s);
    }
  }, 4000);
}
