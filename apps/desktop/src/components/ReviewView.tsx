import { useCallback, useEffect, useMemo, useState } from "react";

import { useT } from "../i18n";
import type { MessageKey } from "../i18n/en";
import { reportError, sessionsOf } from "../lib/actions";
import {
  call,
  type DiffFile,
  type DiffHunk,
  type DiffLine,
  type DiffScope,
  type GitCommitInfo,
  type GitDiffResult,
  type GitStatus,
  type PrDraftResult,
  type ReviewNote,
  type ReviewNoteState,
  type Session,
  type Workspace,
} from "../lib/norn";
import { useStore } from "../lib/store";
import { Button, Icon, Modal, TextField } from "./ui";

type DiffMode = "unified" | "split";

interface NoteAnchorDraft {
  path: string;
  lineStart: number;
  lineEnd: number;
}

export function ReviewView({ workspace: ws }: { workspace: Workspace }) {
  const t = useT();
  const connected = useStore((s) => s.connection.state === "connected");
  const allSessions = useStore((s) => s.sessions);
  const gitTick = useStore((s) => s.gitTick[ws.id] ?? 0);
  const reviewTick = useStore((s) => s.reviewTick[ws.id] ?? 0);

  const runningSessions = useMemo(
    () => sessionsOf(allSessions, ws.id).filter((s) => s.status !== "exited" && s.terminalId !== null),
    [allSessions, ws.id],
  );

  const [scope, setScope] = useState<DiffScope>("base");
  const [mode, setMode] = useState<DiffMode>("unified");
  const [selectedCommit, setSelectedCommit] = useState<string>("");
  const [selectedFile, setSelectedFile] = useState<string | null>(null);
  const [showResolved, setShowResolved] = useState(false);

  const [status, setStatus] = useState<GitStatus | null>(null);
  const [diff, setDiff] = useState<GitDiffResult | null>(null);
  const [commits, setCommits] = useState<GitCommitInfo[]>([]);
  const [notes, setNotes] = useState<ReviewNote[]>([]);
  const [selectedNoteIds, setSelectedNoteIds] = useState<Record<string, boolean>>({});
  const [targetSessionId, setTargetSessionId] = useState<string>("");

  const [anchorDraft, setAnchorDraft] = useState<NoteAnchorDraft | null>(null);
  const [noteBody, setNoteBody] = useState("");
  const [sending, setSending] = useState(false);
  const [banner, setBanner] = useState<string | null>(null);

  // Commit & Push bar state
  const [commitMsg, setCommitMsg] = useState("");
  const [stageAllOnCommit, setStageAllOnCommit] = useState(true);
  const [draftingCommit, setDraftingCommit] = useState(false);
  const [committing, setCommitting] = useState(false);
  const [pushing, setPushing] = useState(false);
  const [prModal, setPrModal] = useState<PrDraftResult | null>(null);

  // Pick a sensible default target running session (prefer non-shell agent).
  useEffect(() => {
    if (runningSessions.some((s) => s.id === targetSessionId)) return;
    const preferred = runningSessions.find((s) => s.agent !== "shell") ?? runningSessions[0];
    setTargetSessionId(preferred?.id ?? "");
  }, [runningSessions, targetSessionId]);

  const loadGit = useCallback(async () => {
    if (!connected) return;
    try {
      const [st, logList] = await Promise.all([
        call("git.status", { workspaceId: ws.id }),
        call("git.log", { workspaceId: ws.id, limit: 20 }).catch(() => [] as GitCommitInfo[]),
      ]);
      setStatus(st);
      setCommits(logList);
      const commitRef = scope === "commit" ? selectedCommit || logList[0]?.hash : undefined;
      if (scope === "commit" && !selectedCommit && logList[0]) {
        setSelectedCommit(logList[0].hash);
      }
      const d = await call("git.diff", {
        workspaceId: ws.id,
        scope,
        ...(commitRef ? { commit: commitRef } : {}),
      });
      setDiff(d);
    } catch (err) {
      await reportError(err);
    }
  }, [connected, ws.id, scope, selectedCommit]);

  const loadNotes = useCallback(async () => {
    if (!connected) return;
    try {
      const list = await call("review.list", { workspaceId: ws.id, includeResolved: showResolved });
      setNotes(list);
      setSelectedNoteIds((prev) => {
        const next: Record<string, boolean> = {};
        for (const n of list) {
          if (n.state === "open") next[n.id] = prev[n.id] ?? true;
          else if (prev[n.id]) next[n.id] = true;
        }
        return next;
      });
    } catch (err) {
      await reportError(err);
    }
  }, [connected, ws.id, showResolved]);

  useEffect(() => {
    void loadGit();
  }, [loadGit, gitTick]);

  useEffect(() => {
    void loadNotes();
  }, [loadNotes, reviewTick, gitTick]);

  const stagedPaths = useMemo(() => new Set(status?.staged.map((f) => f.path) ?? []), [status]);
  const visibleFiles = useMemo(
    () => (diff?.files ?? []).filter((f) => !selectedFile || f.path === selectedFile),
    [diff, selectedFile],
  );
  const chosenNoteIds = useMemo(
    () => notes.filter((n) => selectedNoteIds[n.id] && n.state !== "resolved").map((n) => n.id),
    [notes, selectedNoteIds],
  );

  const toggleStageFile = async (path: string) => {
    try {
      if (stagedPaths.has(path)) await call("git.unstage", { workspaceId: ws.id, paths: [path] });
      else await call("git.stage", { workspaceId: ws.id, paths: [path] });
      await loadGit();
    } catch (err) {
      await reportError(err);
    }
  };

  const stageAll = async (unstage: boolean) => {
    try {
      if (unstage) await call("git.unstage", { workspaceId: ws.id, paths: [] });
      else await call("git.stage", { workspaceId: ws.id, paths: [] });
      await loadGit();
    } catch (err) {
      await reportError(err);
    }
  };

  const onLineClick = (path: string, lineNum: number, shiftKey: boolean) => {
    if (shiftKey && anchorDraft && anchorDraft.path === path) {
      setAnchorDraft({
        path,
        lineStart: Math.min(anchorDraft.lineStart, lineNum),
        lineEnd: Math.max(anchorDraft.lineStart, lineNum),
      });
    } else {
      setAnchorDraft({ path, lineStart: lineNum, lineEnd: lineNum });
      setNoteBody("");
    }
  };

  const submitNote = async () => {
    if (!anchorDraft || !noteBody.trim()) return;
    try {
      await call("review.add", {
        workspaceId: ws.id,
        path: anchorDraft.path,
        lineStart: anchorDraft.lineStart,
        lineEnd: anchorDraft.lineEnd,
        body: noteBody.trim(),
      });
      setAnchorDraft(null);
      setNoteBody("");
      await loadNotes();
    } catch (err) {
      await reportError(err);
    }
  };

  const updateNoteState = async (note: ReviewNote, state: ReviewNoteState) => {
    try {
      await call("review.update", { id: note.id, state });
      await loadNotes();
    } catch (err) {
      await reportError(err);
    }
  };

  const deleteNote = async (id: string) => {
    try {
      await call("review.delete", { id });
      await loadNotes();
    } catch (err) {
      await reportError(err);
    }
  };

  const sendToAgent = async () => {
    if (!targetSessionId || chosenNoteIds.length === 0) return;
    setSending(true);
    try {
      const res = await call("review.sendToAgent", {
        workspaceId: ws.id,
        sessionId: targetSessionId,
        noteIds: chosenNoteIds,
      });
      const sess = runningSessions.find((s) => s.id === res.sessionId);
      setBanner(t("review.sentOk", { count: res.sentNoteIds.length, session: sess?.title ?? res.sessionId }));
      await loadNotes();
    } catch (err) {
      await reportError(err);
    } finally {
      setSending(false);
    }
  };

  const autoDraftCommit = async () => {
    setDraftingCommit(true);
    try {
      const res = await call("git.commitDraft", { workspaceId: ws.id, includeUnstaged: stageAllOnCommit });
      setCommitMsg(res.message);
    } catch (err) {
      await reportError(err);
    } finally {
      setDraftingCommit(false);
    }
  };

  const doCommit = async () => {
    if (!commitMsg.trim()) return;
    setCommitting(true);
    try {
      const res = await call("git.commit", {
        workspaceId: ws.id,
        message: commitMsg.trim(),
        stageAll: stageAllOnCommit,
      });
      setCommitMsg("");
      setBanner(t("review.committed", { hash: res.shortHash, subject: res.subject }));
      await loadGit();
    } catch (err) {
      await reportError(err);
    } finally {
      setCommitting(false);
    }
  };

  const doPush = async () => {
    setPushing(true);
    try {
      const res = await call("git.push", { workspaceId: ws.id, setUpstream: true });
      setBanner(t("review.pushed", { branch: res.branch, remote: res.remote }));
      await loadGit();
    } catch (err) {
      await reportError(err);
    } finally {
      setPushing(false);
    }
  };

  const openPrModal = async () => {
    try {
      const draft = await call("git.prDraft", { workspaceId: ws.id });
      setPrModal(draft);
    } catch (err) {
      await reportError(err);
    }
  };

  const scopes: { id: DiffScope; label: MessageKey }[] = [
    { id: "base", label: "review.scope.base" },
    { id: "unstaged", label: "review.scope.unstaged" },
    { id: "staged", label: "review.scope.staged" },
    { id: "commit", label: "review.scope.commit" },
  ];

  return (
    <div className="flex h-full min-h-0 flex-col bg-bg">
      {/* Toolbar */}
      <div className="flex flex-wrap items-center gap-2 border-b border-line bg-panel px-3 py-2">
        <div className="inline-flex rounded-md border border-line bg-raised p-0.5">
          {scopes.map((s) => (
            <button
              key={s.id}
              type="button"
              onClick={() => {
                setScope(s.id);
                setSelectedFile(null);
              }}
              className={`h-6 rounded px-2 text-[11.5px] transition-colors ${
                scope === s.id ? "bg-panel text-fg shadow-sm" : "text-muted hover:text-fg"
              }`}
            >
              {t(s.label)}
            </button>
          ))}
        </div>

        {scope === "commit" && commits.length > 0 && (
          <select
            value={selectedCommit}
            onChange={(e) => setSelectedCommit(e.target.value)}
            className="h-7 max-w-60 rounded-md border border-line bg-bg px-2 font-mono text-[11.5px] outline-none focus:border-accent"
          >
            {commits.map((c) => (
              <option key={c.hash} value={c.hash}>
                {c.shortHash} {c.subject}
              </option>
            ))}
          </select>
        )}

        <div className="inline-flex rounded-md border border-line bg-raised p-0.5">
          {(["unified", "split"] as const).map((m) => (
            <button
              key={m}
              type="button"
              onClick={() => setMode(m)}
              className={`h-6 rounded px-2 text-[11.5px] transition-colors ${
                mode === m ? "bg-panel text-fg shadow-sm" : "text-muted hover:text-fg"
              }`}
            >
              {t(`review.mode.${m}` as MessageKey)}
            </button>
          ))}
        </div>

        {diff && (
          <span className="font-mono text-[11.5px] text-muted">
            <span className="text-ok">+{diff.totalAdditions}</span>{" "}
            <span className="text-err">-{diff.totalDeletions}</span>
          </span>
        )}

        <div className="ml-auto flex items-center gap-1.5">
          <Button className="h-7 px-2.5 text-[12px]" disabled={!connected || pushing} onClick={() => void doPush()}>
            {pushing ? t("review.pushing") : `${t("review.push")}${status && status.ahead > 0 ? ` (${status.ahead})` : ""}`}
          </Button>
          <Button variant="primary" className="h-7 px-2.5 text-[12px]" disabled={!connected} onClick={() => void openPrModal()}>
            {t("review.pr")}
          </Button>
        </div>
      </div>

      {banner && (
        <div className="flex items-center justify-between border-b border-ok/30 bg-ok/10 px-3 py-1.5 text-[12px] text-ok">
          <span className="selectable truncate">{banner}</span>
          <button type="button" onClick={() => setBanner(null)} className="ml-2 text-ok/80 hover:text-ok">
            {Icon.close}
          </button>
        </div>
      )}

      {/* Main split: file/notes rail + diff content */}
      <div className="flex min-h-0 flex-1">
        {/* Left Rail */}
        <aside className="flex w-60 shrink-0 flex-col border-r border-line bg-panel">
          {/* Files */}
          <div className="flex items-center justify-between border-b border-line px-3 py-2">
            <span className="text-[11px] font-medium text-muted">
              {t("review.files")} ({diff?.files.length ?? 0})
            </span>
            {status?.dirty && (
              <div className="flex gap-1.5 text-[10.5px]">
                <button type="button" onClick={() => void stageAll(false)} className="text-accent hover:underline">
                  {t("review.stageAll")}
                </button>
                {status.staged.length > 0 && (
                  <button type="button" onClick={() => void stageAll(true)} className="text-muted hover:text-fg">
                    {t("review.unstageAll")}
                  </button>
                )}
              </div>
            )}
          </div>
          <div className="max-h-[42%] overflow-y-auto p-1.5">
            {selectedFile && (
              <button
                type="button"
                onClick={() => setSelectedFile(null)}
                className="mb-1 w-full rounded px-2 py-1 text-left text-[11.5px] text-accent hover:bg-raised"
              >
                ← {t("review.allFiles")}
              </button>
            )}
            {(diff?.files ?? []).map((f) => {
              const active = selectedFile === f.path;
              const isStaged = stagedPaths.has(f.path);
              return (
                <div
                  key={f.path}
                  className={`group flex items-center gap-1 rounded px-2 py-1 text-[11.5px] ${
                    active ? "bg-raised text-fg" : "text-muted hover:bg-raised/60 hover:text-fg"
                  }`}
                >
                  <button
                    type="button"
                    onClick={() => setSelectedFile(active ? null : f.path)}
                    className="min-w-0 flex-1 truncate text-left font-mono"
                    title={f.path}
                  >
                    {f.path}
                  </button>
                  <span className="shrink-0 font-mono text-[10px]">
                    <span className="text-ok">+{f.additions}</span>
                    {f.deletions > 0 && <span className="ml-0.5 text-err">-{f.deletions}</span>}
                  </span>
                  {status?.dirty && (
                    <button
                      type="button"
                      title={isStaged ? t("review.unstage") : t("review.stage")}
                      onClick={() => void toggleStageFile(f.path)}
                      className={`ml-0.5 rounded px-1 text-[10px] ${
                        isStaged ? "bg-ok/15 text-ok" : "bg-raised text-muted hover:text-fg"
                      }`}
                    >
                      {isStaged ? "S" : "+"}
                    </button>
                  )}
                </div>
              );
            })}
          </div>

          {/* Review Notes */}
          <div className="flex items-center justify-between border-y border-line px-3 py-2">
            <span className="text-[11px] font-medium text-muted">
              {t("review.notes")} ({notes.length})
            </span>
            <label className="flex items-center gap-1 text-[10.5px] text-muted">
              <input type="checkbox" checked={showResolved} onChange={(e) => setShowResolved(e.target.checked)} />
              {t("review.showResolved")}
            </label>
          </div>
          <div className="min-h-0 flex-1 overflow-y-auto p-2">
            {notes.length === 0 ? (
              <p className="text-[11.5px] text-muted">{t("review.noNotes")}</p>
            ) : (
              <div className="flex flex-col gap-2">
                {notes.map((n) => (
                  <div key={n.id} className="rounded-md border border-line bg-bg p-2 text-[11.5px]">
                    <div className="flex items-center gap-1.5">
                      {n.state !== "resolved" && (
                        <input
                          type="checkbox"
                          checked={!!selectedNoteIds[n.id]}
                          onChange={(e) => setSelectedNoteIds((p) => ({ ...p, [n.id]: e.target.checked }))}
                        />
                      )}
                      <button
                        type="button"
                        onClick={() => setSelectedFile(n.path)}
                        className="min-w-0 flex-1 truncate text-left font-mono text-[10.5px] text-accent hover:underline"
                      >
                        {n.path}:{n.lineStart}
                        {n.lineEnd !== n.lineStart ? `-${n.lineEnd}` : ""}
                      </button>
                      <NoteStatePill state={n.state} />
                    </div>
                    <p className="mt-1 whitespace-pre-wrap text-fg">{n.body}</p>
                    <div className="mt-1.5 flex gap-2 text-[10.5px] text-muted">
                      {n.state === "resolved" ? (
                        <button type="button" onClick={() => void updateNoteState(n, "open")} className="hover:text-fg">
                          {t("review.reopen")}
                        </button>
                      ) : (
                        <button type="button" onClick={() => void updateNoteState(n, "resolved")} className="hover:text-ok">
                          {t("review.resolve")}
                        </button>
                      )}
                      <button type="button" onClick={() => void deleteNote(n.id)} className="ml-auto hover:text-err">
                        {t("session.remove")}
                      </button>
                    </div>
                  </div>
                ))}
              </div>
            )}
          </div>

          {/* Send to Agent footer */}
          <div className="flex flex-col gap-1.5 border-t border-line p-2">
            {runningSessions.length === 0 ? (
              <p className="text-[11px] text-muted">{t("review.noRunningSession")}</p>
            ) : (
              <>
                <select
                  value={targetSessionId}
                  onChange={(e) => setTargetSessionId(e.target.value)}
                  className="h-7 rounded border border-line bg-bg px-2 text-[11.5px] outline-none focus:border-accent"
                >
                  {runningSessions.map((s: Session) => (
                    <option key={s.id} value={s.id}>
                      {s.title}
                    </option>
                  ))}
                </select>
                <Button
                  variant="primary"
                  className="h-7 w-full text-[12px]"
                  disabled={sending || chosenNoteIds.length === 0}
                  onClick={() => void sendToAgent()}
                >
                  {sending ? t("review.sending") : t("review.sendToAgent", { count: chosenNoteIds.length })}
                </Button>
              </>
            )}
          </div>
        </aside>

        {/* Diff Canvas + Commit Bar */}
        <div className="flex min-w-0 flex-1 flex-col">
          <div className="min-h-0 flex-1 overflow-auto p-3">
            {visibleFiles.length === 0 ? (
              <div className="flex h-full items-center justify-center text-muted">{t("review.noChanges")}</div>
            ) : (
              <div className="flex flex-col gap-4">
                {visibleFiles.map((file) => (
                  <DiffFileCard
                    key={file.path}
                    file={file}
                    mode={mode}
                    staged={stagedPaths.has(file.path)}
                    canStage={!!status?.dirty}
                    notes={notes.filter((n) => n.path === file.path)}
                    anchorDraft={anchorDraft?.path === file.path ? anchorDraft : null}
                    noteBody={noteBody}
                    onNoteBodyChange={setNoteBody}
                    onCancelNote={() => setAnchorDraft(null)}
                    onSubmitNote={() => void submitNote()}
                    onLineClick={(line, shift) => onLineClick(file.path, line, shift)}
                    onToggleStage={() => void toggleStageFile(file.path)}
                    onUpdateNoteState={(n, s) => void updateNoteState(n, s)}
                    onDeleteNote={(id) => void deleteNote(id)}
                  />
                ))}
              </div>
            )}
          </div>

          {/* Commit Bar */}
          {status?.dirty && (
            <div className="border-t border-line bg-panel px-3 py-2.5">
              <div className="flex items-start gap-2">
                <textarea
                  rows={2}
                  value={commitMsg}
                  onChange={(e) => setCommitMsg(e.target.value)}
                  placeholder={t("review.commitPlaceholder")}
                  className="selectable min-w-0 flex-1 resize-none rounded-md border border-line bg-bg px-2.5 py-1.5 font-mono text-[12px] outline-none focus:border-accent"
                />
                <div className="flex shrink-0 flex-col gap-1.5">
                  <div className="flex gap-1.5">
                    <Button className="h-7 px-2.5 text-[12px]" disabled={draftingCommit} onClick={() => void autoDraftCommit()}>
                      {draftingCommit ? t("review.drafting") : t("review.autoDraft")}
                    </Button>
                    <Button
                      variant="primary"
                      className="h-7 px-3 text-[12px]"
                      disabled={committing || !commitMsg.trim()}
                      onClick={() => void doCommit()}
                    >
                      {committing ? t("review.committing") : t("review.commit")}
                    </Button>
                  </div>
                  <label className="flex items-center gap-1.5 text-[11px] text-muted">
                    <input
                      type="checkbox"
                      checked={stageAllOnCommit}
                      onChange={(e) => setStageAllOnCommit(e.target.checked)}
                    />
                    {t("review.stageAllOnCommit")}
                  </label>
                </div>
              </div>
            </div>
          )}
        </div>
      </div>

      {prModal && (
        <PrCreateModal
          workspaceId={ws.id}
          draft={prModal}
          onClose={() => setPrModal(null)}
          onCreated={(url) => {
            setPrModal(null);
            setBanner(t("review.prCreated", { url }));
          }}
        />
      )}
    </div>
  );
}

function NoteStatePill({ state }: { state: ReviewNoteState }) {
  const t = useT();
  const cls: Record<ReviewNoteState, string> = {
    open: "bg-accent/15 text-accent",
    sent: "bg-warn/15 text-warn",
    resolved: "bg-ok/15 text-ok",
    stale: "bg-err/15 text-err",
  };
  return (
    <span className={`shrink-0 rounded px-1.5 py-0.5 text-[10px] font-medium ${cls[state]}`}>
      {t(`review.noteState.${state}` as MessageKey)}
    </span>
  );
}

// --------------------------------------------------------------- Diff Card

function DiffFileCard({
  file,
  mode,
  staged,
  canStage,
  notes,
  anchorDraft,
  noteBody,
  onNoteBodyChange,
  onCancelNote,
  onSubmitNote,
  onLineClick,
  onToggleStage,
  onUpdateNoteState,
  onDeleteNote,
}: {
  file: DiffFile;
  mode: DiffMode;
  staged: boolean;
  canStage: boolean;
  notes: ReviewNote[];
  anchorDraft: NoteAnchorDraft | null;
  noteBody: string;
  onNoteBodyChange: (v: string) => void;
  onCancelNote: () => void;
  onSubmitNote: () => void;
  onLineClick: (lineNum: number, shift: boolean) => void;
  onToggleStage: () => void;
  onUpdateNoteState: (note: ReviewNote, state: ReviewNoteState) => void;
  onDeleteNote: (id: string) => void;
}) {
  const t = useT();
  return (
    <div className="overflow-hidden rounded-lg border border-line bg-panel">
      <div className="flex items-center gap-2 border-b border-line bg-raised/60 px-3 py-1.5 text-[12px]">
        <span className="selectable truncate font-mono font-medium">{file.path}</span>
        {file.oldPath && file.oldPath !== file.path && (
          <span className="truncate font-mono text-[11px] text-muted">← {file.oldPath}</span>
        )}
        <span className="font-mono text-[11px]">
          <span className="text-ok">+{file.additions}</span>{" "}
          <span className="text-err">-{file.deletions}</span>
        </span>
        {canStage && (
          <button
            type="button"
            onClick={onToggleStage}
            className="ml-auto rounded border border-line bg-panel px-2 py-0.5 text-[11px] text-muted hover:text-fg"
          >
            {staged ? t("review.unstage") : t("review.stage")}
          </button>
        )}
      </div>

      {file.binary ? (
        <div className="px-3 py-4 text-[12px] text-muted">{t("review.binary")}</div>
      ) : (
        <div className="overflow-x-auto font-mono text-[12px] leading-5">
          {file.hunks.map((hunk, hi) => (
            <div key={hi}>
              <div className="border-y border-line/70 bg-raised/40 px-3 py-0.5 text-[11px] text-muted">
                {hunk.header}
              </div>
              {mode === "unified" ? (
                <UnifiedHunk
                  hunk={hunk}
                  notes={notes}
                  anchorDraft={anchorDraft}
                  noteBody={noteBody}
                  onNoteBodyChange={onNoteBodyChange}
                  onCancelNote={onCancelNote}
                  onSubmitNote={onSubmitNote}
                  onLineClick={onLineClick}
                  onUpdateNoteState={onUpdateNoteState}
                  onDeleteNote={onDeleteNote}
                />
              ) : (
                <SplitHunk
                  hunk={hunk}
                  notes={notes}
                  anchorDraft={anchorDraft}
                  noteBody={noteBody}
                  onNoteBodyChange={onNoteBodyChange}
                  onCancelNote={onCancelNote}
                  onSubmitNote={onSubmitNote}
                  onLineClick={onLineClick}
                  onUpdateNoteState={onUpdateNoteState}
                  onDeleteNote={onDeleteNote}
                />
              )}
            </div>
          ))}
        </div>
      )}
    </div>
  );
}

interface HunkProps {
  hunk: DiffHunk;
  notes: ReviewNote[];
  anchorDraft: NoteAnchorDraft | null;
  noteBody: string;
  onNoteBodyChange: (v: string) => void;
  onCancelNote: () => void;
  onSubmitNote: () => void;
  onLineClick: (lineNum: number, shift: boolean) => void;
  onUpdateNoteState: (note: ReviewNote, state: ReviewNoteState) => void;
  onDeleteNote: (id: string) => void;
}

function UnifiedHunk(p: HunkProps) {
  return (
    <table className="w-full border-collapse">
      <tbody>
        {p.hunk.lines.map((line, i) => {
          const lineNum = line.newLine ?? line.oldLine;
          const inRange =
            p.anchorDraft &&
            line.newLine !== null &&
            line.newLine >= p.anchorDraft.lineStart &&
            line.newLine <= p.anchorDraft.lineEnd;
          const lineNotes = line.newLine !== null ? p.notes.filter((n) => n.lineEnd === line.newLine) : [];
          const showDraftHere = p.anchorDraft && line.newLine === p.anchorDraft.lineEnd;
          const bg = inRange
            ? "bg-accent/15"
            : line.kind === "add"
              ? "bg-ok/10"
              : line.kind === "del"
                ? "bg-err/10"
                : "";
          return (
            <UnifiedRow
              key={i}
              line={line}
              bg={bg}
              clickableLine={line.newLine}
              onLineClick={p.onLineClick}
              notes={lineNotes}
              showDraft={!!showDraftHere}
              anchorDraft={p.anchorDraft}
              noteBody={p.noteBody}
              onNoteBodyChange={p.onNoteBodyChange}
              onCancelNote={p.onCancelNote}
              onSubmitNote={p.onSubmitNote}
              onUpdateNoteState={p.onUpdateNoteState}
              onDeleteNote={p.onDeleteNote}
              keyHint={lineNum ?? i}
            />
          );
        })}
      </tbody>
    </table>
  );
}

function UnifiedRow({
  line,
  bg,
  clickableLine,
  onLineClick,
  notes,
  showDraft,
  anchorDraft,
  noteBody,
  onNoteBodyChange,
  onCancelNote,
  onSubmitNote,
  onUpdateNoteState,
  onDeleteNote,
}: {
  line: DiffLine;
  bg: string;
  clickableLine: number | null;
  onLineClick: (lineNum: number, shift: boolean) => void;
  notes: ReviewNote[];
  showDraft: boolean;
  anchorDraft: NoteAnchorDraft | null;
  noteBody: string;
  onNoteBodyChange: (v: string) => void;
  onCancelNote: () => void;
  onSubmitNote: () => void;
  onUpdateNoteState: (note: ReviewNote, state: ReviewNoteState) => void;
  onDeleteNote: (id: string) => void;
  keyHint: number;
}) {
  const mark = line.kind === "add" ? "+" : line.kind === "del" ? "-" : " ";
  const markColor = line.kind === "add" ? "text-ok" : line.kind === "del" ? "text-err" : "text-muted/60";
  return (
    <>
      <tr className={`group ${bg}`}>
        <td className="w-10 select-none border-r border-line/50 px-2 text-right text-[11px] text-muted/70">
          {line.oldLine ?? ""}
        </td>
        <td className="w-10 select-none border-r border-line/50 px-2 text-right text-[11px] text-muted/70">
          {clickableLine !== null ? (
            <button
              type="button"
              onClick={(e) => onLineClick(clickableLine, e.shiftKey)}
              className="w-full text-right hover:font-semibold hover:text-accent"
              title="Click to add review note (Shift+click for range)"
            >
              {clickableLine}
            </button>
          ) : (
            ""
          )}
        </td>
        <td className={`w-5 select-none text-center ${markColor}`}>{mark}</td>
        <td className="selectable whitespace-pre pr-3">{line.content}</td>
      </tr>
      {(notes.length > 0 || showDraft) && (
        <tr>
          <td colSpan={4} className="border-y border-line bg-bg px-4 py-2 font-sans">
            <InlineNoteStack
              notes={notes}
              draft={showDraft ? anchorDraft : null}
              noteBody={noteBody}
              onNoteBodyChange={onNoteBodyChange}
              onCancelNote={onCancelNote}
              onSubmitNote={onSubmitNote}
              onUpdateNoteState={onUpdateNoteState}
              onDeleteNote={onDeleteNote}
            />
          </td>
        </tr>
      )}
    </>
  );
}

interface SplitPair {
  left: DiffLine | null;
  right: DiffLine | null;
}

function buildSplitPairs(lines: DiffLine[]): SplitPair[] {
  const out: SplitPair[] = [];
  let i = 0;
  while (i < lines.length) {
    const l = lines[i];
    if (!l) break;
    if (l.kind === "context") {
      out.push({ left: l, right: l });
      i++;
      continue;
    }
    const dels: DiffLine[] = [];
    const adds: DiffLine[] = [];
    while (i < lines.length && lines[i]?.kind === "del") {
      dels.push(lines[i]!);
      i++;
    }
    while (i < lines.length && lines[i]?.kind === "add") {
      adds.push(lines[i]!);
      i++;
    }
    const max = Math.max(dels.length, adds.length);
    for (let k = 0; k < max; k++) {
      out.push({ left: dels[k] ?? null, right: adds[k] ?? null });
    }
  }
  return out;
}

function SplitHunk(p: HunkProps) {
  const pairs = useMemo(() => buildSplitPairs(p.hunk.lines), [p.hunk.lines]);
  return (
    <table className="w-full table-fixed border-collapse">
      <tbody>
        {pairs.map((pair, idx) => {
          const rNum = pair.right?.newLine ?? null;
          const lineNotes = rNum !== null ? p.notes.filter((n) => n.lineEnd === rNum) : [];
          const showDraftHere = p.anchorDraft && rNum === p.anchorDraft.lineEnd;
          const inRange =
            p.anchorDraft && rNum !== null && rNum >= p.anchorDraft.lineStart && rNum <= p.anchorDraft.lineEnd;
          const leftBg = pair.left?.kind === "del" ? "bg-err/10" : "";
          const rightBg = inRange ? "bg-accent/15" : pair.right?.kind === "add" ? "bg-ok/10" : "";
          return (
            <SplitRow
              key={idx}
              pair={pair}
              leftBg={leftBg}
              rightBg={rightBg}
              onLineClick={p.onLineClick}
              notes={lineNotes}
              showDraft={!!showDraftHere}
              anchorDraft={p.anchorDraft}
              noteBody={p.noteBody}
              onNoteBodyChange={p.onNoteBodyChange}
              onCancelNote={p.onCancelNote}
              onSubmitNote={p.onSubmitNote}
              onUpdateNoteState={p.onUpdateNoteState}
              onDeleteNote={p.onDeleteNote}
            />
          );
        })}
      </tbody>
    </table>
  );
}

function SplitRow({
  pair,
  leftBg,
  rightBg,
  onLineClick,
  notes,
  showDraft,
  anchorDraft,
  noteBody,
  onNoteBodyChange,
  onCancelNote,
  onSubmitNote,
  onUpdateNoteState,
  onDeleteNote,
}: {
  pair: SplitPair;
  leftBg: string;
  rightBg: string;
  onLineClick: (lineNum: number, shift: boolean) => void;
  notes: ReviewNote[];
  showDraft: boolean;
  anchorDraft: NoteAnchorDraft | null;
  noteBody: string;
  onNoteBodyChange: (v: string) => void;
  onCancelNote: () => void;
  onSubmitNote: () => void;
  onUpdateNoteState: (note: ReviewNote, state: ReviewNoteState) => void;
  onDeleteNote: (id: string) => void;
}) {
  const rNum = pair.right?.newLine ?? null;
  return (
    <>
      <tr>
        <td className={`w-10 select-none border-r border-line/50 px-1.5 text-right text-[11px] text-muted/70 ${leftBg}`}>
          {pair.left?.oldLine ?? ""}
        </td>
        <td className={`selectable w-1/2 overflow-x-hidden whitespace-pre border-r border-line px-2 ${leftBg}`}>
          {pair.left?.content ?? ""}
        </td>
        <td className={`w-10 select-none border-r border-line/50 px-1.5 text-right text-[11px] text-muted/70 ${rightBg}`}>
          {rNum !== null ? (
            <button
              type="button"
              onClick={(e) => onLineClick(rNum, e.shiftKey)}
              className="w-full text-right hover:font-semibold hover:text-accent"
            >
              {rNum}
            </button>
          ) : (
            ""
          )}
        </td>
        <td className={`selectable w-1/2 overflow-x-hidden whitespace-pre px-2 ${rightBg}`}>
          {pair.right?.content ?? ""}
        </td>
      </tr>
      {(notes.length > 0 || showDraft) && (
        <tr>
          <td colSpan={4} className="border-y border-line bg-bg px-4 py-2 font-sans">
            <InlineNoteStack
              notes={notes}
              draft={showDraft ? anchorDraft : null}
              noteBody={noteBody}
              onNoteBodyChange={onNoteBodyChange}
              onCancelNote={onCancelNote}
              onSubmitNote={onSubmitNote}
              onUpdateNoteState={onUpdateNoteState}
              onDeleteNote={onDeleteNote}
            />
          </td>
        </tr>
      )}
    </>
  );
}

function InlineNoteStack({
  notes,
  draft,
  noteBody,
  onNoteBodyChange,
  onCancelNote,
  onSubmitNote,
  onUpdateNoteState,
  onDeleteNote,
}: {
  notes: ReviewNote[];
  draft: NoteAnchorDraft | null;
  noteBody: string;
  onNoteBodyChange: (v: string) => void;
  onCancelNote: () => void;
  onSubmitNote: () => void;
  onUpdateNoteState: (note: ReviewNote, state: ReviewNoteState) => void;
  onDeleteNote: (id: string) => void;
}) {
  const t = useT();
  return (
    <div className="flex flex-col gap-2">
      {notes.map((n) => (
        <div key={n.id} className="rounded-md border border-line bg-panel p-2.5 text-[12px]">
          <div className="flex items-center gap-2">
            <span className="font-mono text-[11px] text-muted">
              L{n.lineStart}
              {n.lineEnd !== n.lineStart ? `-L${n.lineEnd}` : ""}
            </span>
            <NoteStatePill state={n.state} />
            <div className="ml-auto flex gap-2 text-[11px] text-muted">
              {n.state === "resolved" ? (
                <button type="button" onClick={() => onUpdateNoteState(n, "open")} className="hover:text-fg">
                  {t("review.reopen")}
                </button>
              ) : (
                <button type="button" onClick={() => onUpdateNoteState(n, "resolved")} className="hover:text-ok">
                  {t("review.resolve")}
                </button>
              )}
              <button type="button" onClick={() => onDeleteNote(n.id)} className="hover:text-err">
                {t("session.remove")}
              </button>
            </div>
          </div>
          <p className="mt-1 whitespace-pre-wrap text-fg">{n.body}</p>
        </div>
      ))}
      {draft && (
        <div className="rounded-md border border-accent/40 bg-panel p-2.5">
          <div className="mb-1.5 text-[11.5px] font-medium text-accent">
            {t("review.addNote", {
              loc:
                draft.lineStart === draft.lineEnd
                  ? `${draft.path}:${draft.lineStart}`
                  : `${draft.path}:${draft.lineStart}-${draft.lineEnd}`,
            })}
          </div>
          <textarea
            rows={2}
            autoFocus
            value={noteBody}
            onChange={(e) => onNoteBodyChange(e.target.value)}
            onKeyDown={(e) => {
              if ((e.metaKey || e.ctrlKey) && e.key === "Enter") onSubmitNote();
              if (e.key === "Escape") onCancelNote();
            }}
            placeholder={t("review.notePlaceholder")}
            className="selectable w-full resize-none rounded border border-line bg-bg px-2.5 py-1.5 text-[12.5px] outline-none focus:border-accent"
          />
          <div className="mt-2 flex justify-end gap-2">
            <Button className="h-7 px-2.5 text-[12px]" onClick={onCancelNote}>
              {t("ws.cancel")}
            </Button>
            <Button variant="primary" className="h-7 px-3 text-[12px]" disabled={!noteBody.trim()} onClick={onSubmitNote}>
              {t("review.noteSave")}
            </Button>
          </div>
        </div>
      )}
    </div>
  );
}

// ------------------------------------------------------------ PR Create Modal

function PrCreateModal({
  workspaceId,
  draft,
  onClose,
  onCreated,
}: {
  workspaceId: string;
  draft: PrDraftResult;
  onClose: () => void;
  onCreated: (url: string) => void;
}) {
  const t = useT();
  const [title, setTitle] = useState(draft.title);
  const [body, setBody] = useState(draft.body);
  const [baseBranch, setBaseBranch] = useState(draft.baseBranch);
  const [isDraft, setIsDraft] = useState(false);
  const [creating, setCreating] = useState(false);

  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    setCreating(true);
    try {
      const res = await call("git.prCreate", {
        workspaceId,
        title: title.trim(),
        body,
        baseBranch: baseBranch.trim(),
        draft: isDraft,
      });
      onCreated(res.url);
    } catch (err) {
      await reportError(err);
    } finally {
      setCreating(false);
    }
  };

  return (
    <Modal title={t("review.prTitle")} onClose={onClose}>
      <form onSubmit={(e) => void submit(e)} className="flex flex-col gap-3">
        {!draft.ghInstalled && (
          <div className="rounded-md border border-warn/30 bg-warn/10 px-3 py-2 text-[12px] text-warn">
            {t("review.prNoGh")}
          </div>
        )}
        <TextField label={t("review.prTitleLabel")} value={title} onChange={(e) => setTitle(e.target.value)} required />
        <TextField
          label={t("review.prBaseLabel")}
          value={baseBranch}
          onChange={(e) => setBaseBranch(e.target.value)}
          hint={`${draft.headBranch} → ${baseBranch}`}
        />
        <label className="flex flex-col gap-1.5">
          <span className="text-[12px] font-medium">{t("review.prBodyLabel")}</span>
          <textarea
            rows={7}
            value={body}
            onChange={(e) => setBody(e.target.value)}
            className="selectable rounded-md border border-line bg-bg px-2.5 py-2 font-mono text-[12px] outline-none focus:border-accent"
          />
        </label>
        <label className="flex items-center gap-2 text-[12px] text-muted">
          <input type="checkbox" checked={isDraft} onChange={(e) => setIsDraft(e.target.checked)} />
          {t("review.prDraft")}
        </label>
        <div className="flex justify-end gap-2 pt-2">
          <Button onClick={onClose}>{t("ws.cancel")}</Button>
          <Button variant="primary" type="submit" disabled={creating || !draft.ghInstalled || !title.trim()}>
            {creating ? t("review.prCreating") : t("review.pr")}
          </Button>
        </div>
      </form>
    </Modal>
  );
}
