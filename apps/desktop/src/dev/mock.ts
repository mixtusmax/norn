// Dev-only UI preview: open the Vite dev server with `?mock` in any browser.
// Fakes the Tauri host and the daemon with sample data so the UI can be
// checked without running the app. Never active in production builds.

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
