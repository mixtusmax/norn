import { useEffect, useMemo, useRef, useState } from "react";

import { useT } from "../i18n";
import type { MessageKey } from "../i18n/en";
import { removeSession, sessionsOf, startSession, stopSession } from "../lib/actions";
import { call, type AgentKind, type Session, type Workspace } from "../lib/norn";
import { setLayout, useStore } from "../lib/store";
import { ReviewView } from "./ReviewView";
import { TerminalView } from "./TerminalView";
import { Button, Icon, IconButton, StatusDot } from "./ui";

type Pane = "active" | "split";

export function WorkspaceView({ workspace: ws }: { workspace: Workspace }) {
  const t = useT();
  const allSessions = useStore((s) => s.sessions);
  const layout = useStore((s) => s.layouts[ws.id]);
  const project = useStore((s) => s.projects[ws.projectId]);
  const gitTick = useStore((s) => s.gitTick[ws.id] ?? 0);
  const reviewTick = useStore((s) => s.reviewTick[ws.id] ?? 0);
  const connected = useStore((s) => s.connection.state === "connected");
  const sessions = useMemo(() => sessionsOf(allSessions, ws.id), [allSessions, ws.id]);
  const [focus, setFocus] = useState<Pane>("active");
  const [reviewOpen, setReviewOpen] = useState(false);
  const [dirtyCount, setDirtyCount] = useState(0);
  const [openNotesCount, setOpenNotesCount] = useState(0);

  useEffect(() => {
    if (!connected || !project?.isGit) return;
    void call("git.status", { workspaceId: ws.id })
      .then((st) => {
        const paths = new Set([
          ...st.staged.map((f) => f.path),
          ...st.unstaged.map((f) => f.path),
          ...st.untracked.map((f) => f.path),
        ]);
        setDirtyCount(paths.size);
      })
      .catch(() => {});
  }, [connected, project?.isGit, ws.id, gitTick]);

  useEffect(() => {
    if (!connected) return;
    void call("review.list", { workspaceId: ws.id, includeResolved: false })
      .then((notes) => setOpenNotesCount(notes.length))
      .catch(() => {});
  }, [connected, ws.id, reviewTick, gitTick]);

  // Keep the layout pointing at sessions that exist.
  const exists = (id?: string) => !!id && sessions.some((s) => s.id === id);
  // Default: whatever needs the user, else the newest running session.
  const fallback =
    sessions.find((s) => s.status === "waiting_input") ?? sessions.findLast((s) => s.status !== "exited") ?? sessions.at(-1);
  const activeId = exists(layout?.active) ? layout?.active : fallback?.id;
  const splitOn = layout?.split !== undefined;
  const splitId = exists(layout?.split) ? layout?.split : undefined;
  const pane = splitOn ? focus : "active";

  const pick = (id: string) => {
    if (pane === "split") setLayout(ws.id, { split: id });
    else setLayout(ws.id, { active: id });
  };
  const toggleSplit = () => {
    if (splitOn) {
      setLayout(ws.id, { split: undefined });
      setFocus("active");
    } else {
      const other = sessions.find((s) => s.id !== activeId);
      setLayout(ws.id, { split: other?.id ?? "" });
      setFocus("split");
    }
  };

  return (
    <div className="flex h-full min-h-0 flex-col">
      <header className="flex h-12 shrink-0 items-center gap-3 border-b border-line px-4">
        <div className="min-w-0">
          <div className="flex items-center gap-2">
            <span className="truncate font-medium">{ws.kind === "main" ? (project?.name ?? ws.name) : ws.name}</span>
            {ws.branch && (
              <span className="flex items-center gap-1 rounded bg-raised px-1.5 py-0.5 font-mono text-[11px] text-muted">
                {Icon.branch}
                {ws.branch}
              </span>
            )}
          </div>
          <div className="selectable truncate text-[11px] text-muted" title={ws.path}>
            {ws.path}
          </div>
        </div>
        <div className="ml-auto flex items-center gap-1.5">
          {project?.isGit && (
            <Button
              variant={reviewOpen ? "primary" : "ghost"}
              className="h-7 px-2.5 text-[12px]"
              onClick={() => setReviewOpen(!reviewOpen)}
            >
              {t("review.tab")}
              {(dirtyCount > 0 || openNotesCount > 0) && (
                <span
                  className={`rounded-full px-1.5 py-0.2 font-mono text-[10.5px] ${
                    reviewOpen ? "bg-black/20" : "bg-raised text-fg"
                  }`}
                >
                  {dirtyCount}
                  {openNotesCount > 0 ? `·${openNotesCount}` : ""}
                </span>
              )}
            </Button>
          )}
          <IconButton label={splitOn ? t("ws.unsplit") : t("ws.split")} onClick={toggleSplit} className={splitOn ? "text-fg" : ""}>
            {Icon.split}
          </IconButton>
          <NewSessionMenu workspaceId={ws.id} />
        </div>
      </header>

      {sessions.length > 0 && (
        <div role="tablist" className="flex h-9 shrink-0 items-end gap-0.5 overflow-x-auto border-b border-line bg-panel px-2">
          {sessions.map((s) => (
            <SessionTab
              key={s.id}
              session={s}
              active={s.id === activeId}
              inSplit={s.id === splitId}
              onSelect={() => pick(s.id)}
            />
          ))}
        </div>
      )}

      <div className="flex min-h-0 flex-1">
        {reviewOpen && sessions.length === 0 ? (
          <div className="min-w-0 flex-1">
            <ReviewView workspace={ws} />
          </div>
        ) : sessions.length === 0 ? (
          <EmptyWorkspace workspaceId={ws.id} />
        ) : (
          <>
            <PaneBox focused={pane === "active" && (splitOn || reviewOpen)} onFocus={() => setFocus("active")}>
              <SessionPane session={sessions.find((s) => s.id === activeId)} focused={pane === "active"} />
            </PaneBox>
            {reviewOpen ? (
              <div className="min-w-0 flex-[1.25] border-l border-line">
                <ReviewView workspace={ws} />
              </div>
            ) : (
              splitOn && (
                <PaneBox focused={pane === "split"} onFocus={() => setFocus("split")} border>
                  {splitId ? (
                    <SessionPane session={sessions.find((s) => s.id === splitId)} focused={pane === "split"} />
                  ) : (
                    <div className="flex h-full items-center justify-center text-muted">{t("session.pickForSplit")}</div>
                  )}
                </PaneBox>
              )
            )}
          </>
        )}
      </div>
    </div>
  );
}

function PaneBox({
  focused,
  onFocus,
  border = false,
  children,
}: {
  focused: boolean;
  onFocus: () => void;
  border?: boolean;
  children: React.ReactNode;
}) {
  return (
    <div
      className={`relative min-w-0 flex-1 bg-[var(--term-bg)] ${border ? "border-l border-line" : ""}`}
      onMouseDownCapture={onFocus}
      onFocusCapture={onFocus}
    >
      {focused && <div className="pointer-events-none absolute inset-x-0 top-0 z-10 h-0.5 bg-accent/70" />}
      {children}
    </div>
  );
}

function SessionTab({
  session: s,
  active,
  inSplit,
  onSelect,
}: {
  session: Session;
  active: boolean;
  inSplit: boolean;
  onSelect: () => void;
}) {
  const t = useT();
  const running = s.status !== "exited" && s.terminalId !== null;
  const close = () =>
    running ? void stopSession(s, t("session.stopConfirm", { title: s.title })) : void removeSession(s);
  return (
    <div
      role="tab"
      aria-selected={active}
      className={`group flex h-8 shrink-0 items-center gap-2 rounded-t-md border border-b-0 pl-2.5 pr-1 transition-colors ${
        active || inSplit ? "border-line bg-[var(--term-bg)] text-fg" : "border-transparent text-muted hover:text-fg"
      } ${s.status === "exited" ? "opacity-60" : ""}`}
      title={s.statusDetail ?? t(`status.${s.status}` as MessageKey)}
    >
      <button type="button" onClick={onSelect} onAuxClick={(e) => e.button === 1 && close()} className="flex items-center gap-2">
        <StatusDot status={s.status} />
        <span className="max-w-44 truncate">{s.title}</span>
        {inSplit && <span className="text-muted">{Icon.split}</span>}
      </button>
      <IconButton
        label={running ? t("session.stop") : t("session.remove")}
        onClick={close}
        className="opacity-0 group-hover:opacity-100 aria-selected:opacity-100"
      >
        {Icon.close}
      </IconButton>
    </div>
  );
}

function SessionPane({ session, focused }: { session: Session | undefined; focused: boolean }) {
  const t = useT();
  if (!session) return null;
  const ended = session.status === "exited";
  return (
    <div className="flex h-full flex-col">
      {session.status === "waiting_input" && session.statusDetail && (
        <div className="flex shrink-0 items-center gap-2 border-b border-warn/30 bg-warn/10 px-4 py-1.5 text-[12px] text-warn">
          <StatusDot status="waiting_input" />
          {session.statusDetail}
        </div>
      )}
      <div className="min-h-0 flex-1">
        {session.terminalId !== null ? (
          <TerminalView terminalId={session.terminalId} focused={focused && !ended} />
        ) : (
          <div className="flex h-full items-center justify-center p-8 text-center text-muted">{t("session.noScreen")}</div>
        )}
      </div>
      {ended && <EndedBar session={session} />}
    </div>
  );
}

function EndedBar({ session: s }: { session: Session }) {
  const t = useT();
  const code = s.exitCode;
  return (
    <div className="flex shrink-0 items-center gap-3 border-t border-line bg-panel px-4 py-2">
      <span className="text-muted">
        {t("session.exited")}
        {code !== null && code !== 0 && ` · ${t("session.exitedCode", { code })}`}
      </span>
      <div className="ml-auto flex gap-2">
        {s.agent !== "shell" && s.agentSessionRef && (
          <Button variant="primary" onClick={() => void startSession(s.workspaceId, s.agent, s.id)}>
            {t("session.resume")}
          </Button>
        )}
        <Button onClick={() => void startSession(s.workspaceId, s.agent)}>{t("session.restart")}</Button>
        <Button onClick={() => void removeSession(s)}>{t("session.remove")}</Button>
      </div>
    </div>
  );
}

const AGENT_ORDER: AgentKind[] = ["claude-code", "codex", "shell"];

function NewSessionMenu({ workspaceId }: { workspaceId: string }) {
  const t = useT();
  const agents = useStore((s) => s.agents);
  const profilesMap = useStore((s) => s.profiles);
  const profiles = useMemo(() => Object.values(profilesMap), [profilesMap]);
  const [open, setOpen] = useState(false);
  const [profileOverride, setProfileOverride] = useState("");
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const close = (e: MouseEvent) => !ref.current?.contains(e.target as Node) && setOpen(false);
    window.addEventListener("mousedown", close);
    return () => window.removeEventListener("mousedown", close);
  }, [open]);
  return (
    <div ref={ref} className="relative">
      <Button variant="primary" onClick={() => setOpen(!open)} aria-expanded={open}>
        {Icon.plus}
        {t("session.new")}
      </Button>
      {open && (
        <div className="absolute right-0 top-9 z-20 w-64 rounded-md border border-line bg-panel p-1 shadow-lg">
          {AGENT_ORDER.map((kind) => {
            const info = agents.find((a) => a.kind === kind);
            const installed = info?.installed ?? kind === "shell";
            return (
              <button
                key={kind}
                type="button"
                disabled={!installed}
                onClick={() => {
                  setOpen(false);
                  void startSession(
                    workspaceId,
                    kind,
                    undefined,
                    kind !== "shell" && profileOverride ? profileOverride : undefined,
                  );
                }}
                className="flex w-full items-center justify-between rounded px-2.5 py-2 text-left hover:bg-raised disabled:opacity-50 disabled:hover:bg-transparent"
              >
                <span>{info?.displayName ?? kind}</span>
                {!installed && <span className="text-[11px] text-muted">{t("session.notInstalled")}</span>}
              </button>
            );
          })}
          {profiles.length > 0 && (
            <div className="mt-1 border-t border-line px-2 py-2">
              <label className="flex flex-col gap-1">
                <span className="text-[10.5px] text-muted">{t("session.profileOverride")}</span>
                <select
                  value={profileOverride}
                  onChange={(e) => setProfileOverride(e.target.value)}
                  className="h-7 rounded border border-line bg-bg px-1.5 text-[11.5px] outline-none focus:border-accent"
                >
                  <option value="">{t("session.profileGlobal")}</option>
                  {profiles.map((p) => (
                    <option key={p.id} value={p.id}>
                      {p.name}
                    </option>
                  ))}
                </select>
              </label>
            </div>
          )}
        </div>
      )}
    </div>
  );
}

function EmptyWorkspace({ workspaceId }: { workspaceId: string }) {
  const t = useT();
  const agents = useStore((s) => s.agents);
  return (
    <div className="flex flex-1 flex-col items-center justify-center gap-4 p-8 text-center">
      <div>
        <p className="font-medium">{t("session.empty")}</p>
        <p className="mt-1 text-muted">{t("session.emptyHint")}</p>
      </div>
      <div className="flex gap-2">
        {AGENT_ORDER.map((kind) => {
          const info = agents.find((a) => a.kind === kind);
          const installed = info?.installed ?? kind === "shell";
          return (
            <Button
              key={kind}
              variant={kind === "claude-code" ? "primary" : "ghost"}
              disabled={!installed}
              title={installed ? undefined : t("session.notInstalled")}
              onClick={() => void startSession(workspaceId, kind)}
            >
              {info?.displayName ?? kind}
            </Button>
          );
        })}
      </div>
    </div>
  );
}
