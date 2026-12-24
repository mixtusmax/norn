// Typed access to nornd through the Tauri bridge (src-tauri/src/bridge.rs).

import { Channel, invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

import type { ConnectionState } from "../generated/desktop/ConnectionState";
import type { AgentInfo } from "../generated/protocol/AgentInfo";
import type { AgentKind } from "../generated/protocol/AgentKind";
import type { ApiStyle } from "../generated/protocol/ApiStyle";
import type { AppliedFile } from "../generated/protocol/AppliedFile";
import type { AuthStyle } from "../generated/protocol/AuthStyle";
import type { BackupListParams } from "../generated/protocol/BackupListParams";
import type { BackupRestoreResult } from "../generated/protocol/BackupRestoreResult";
import type { BalanceQuery } from "../generated/protocol/BalanceQuery";
import type { CommitDraftResult } from "../generated/protocol/CommitDraftResult";
import type { ConfigBackup } from "../generated/protocol/ConfigBackup";
import type { DaemonInfo } from "../generated/protocol/DaemonInfo";
import type { DiffFile } from "../generated/protocol/DiffFile";
import type { DiffHunk } from "../generated/protocol/DiffHunk";
import type { DiffLine } from "../generated/protocol/DiffLine";
import type { DiffLineKind } from "../generated/protocol/DiffLineKind";
import type { DiffScope } from "../generated/protocol/DiffScope";
import type { Event as DaemonEvent } from "../generated/protocol/Event";
import type { FileChangeKind } from "../generated/protocol/FileChangeKind";
import type { GitCommitDraftParams } from "../generated/protocol/GitCommitDraftParams";
import type { GitCommitInfo } from "../generated/protocol/GitCommitInfo";
import type { GitCommitParams } from "../generated/protocol/GitCommitParams";
import type { GitCommitResult } from "../generated/protocol/GitCommitResult";
import type { GitDiffParams } from "../generated/protocol/GitDiffParams";
import type { GitDiffResult } from "../generated/protocol/GitDiffResult";
import type { GitFileChange } from "../generated/protocol/GitFileChange";
import type { GitLogParams } from "../generated/protocol/GitLogParams";
import type { GitPrCreateParams } from "../generated/protocol/GitPrCreateParams";
import type { GitPrDraftParams } from "../generated/protocol/GitPrDraftParams";
import type { GitPushParams } from "../generated/protocol/GitPushParams";
import type { GitPushResult } from "../generated/protocol/GitPushResult";
import type { GitStageParams } from "../generated/protocol/GitStageParams";
import type { GitStatus } from "../generated/protocol/GitStatus";
import type { IdParams } from "../generated/protocol/IdParams";
import type { ModelPrice } from "../generated/protocol/ModelPrice";
import type { Notice } from "../generated/protocol/Notice";
import type { PrCreateResult } from "../generated/protocol/PrCreateResult";
import type { PrDraftResult } from "../generated/protocol/PrDraftResult";
import type { PresetCategory } from "../generated/protocol/PresetCategory";
import type { PricingSaveParams } from "../generated/protocol/PricingSaveParams";
import type { Profile } from "../generated/protocol/Profile";
import type { ProfileApplyResult } from "../generated/protocol/ProfileApplyResult";
import type { ProfileEntry } from "../generated/protocol/ProfileEntry";
import type { ProfileSaveParams } from "../generated/protocol/ProfileSaveParams";
import type { Project } from "../generated/protocol/Project";
import type { ProjectAddParams } from "../generated/protocol/ProjectAddParams";
import type { Provider } from "../generated/protocol/Provider";
import type { ProviderBalanceResult } from "../generated/protocol/ProviderBalanceResult";
import type { ProviderLoginParams } from "../generated/protocol/ProviderLoginParams";
import type { ProviderLoginResult } from "../generated/protocol/ProviderLoginResult";
import type { ProviderPreset } from "../generated/protocol/ProviderPreset";
import type { ProviderSaveParams } from "../generated/protocol/ProviderSaveParams";
import type { ProviderTestParams } from "../generated/protocol/ProviderTestParams";
import type { ProviderTestResult } from "../generated/protocol/ProviderTestResult";
import type { ReviewAddParams } from "../generated/protocol/ReviewAddParams";
import type { ReviewListParams } from "../generated/protocol/ReviewListParams";
import type { ReviewNote } from "../generated/protocol/ReviewNote";
import type { ReviewNoteState } from "../generated/protocol/ReviewNoteState";
import type { ReviewSendParams } from "../generated/protocol/ReviewSendParams";
import type { ReviewSendResult } from "../generated/protocol/ReviewSendResult";
import type { ReviewUpdateParams } from "../generated/protocol/ReviewUpdateParams";
import type { Session } from "../generated/protocol/Session";
import type { SessionListParams } from "../generated/protocol/SessionListParams";
import type { SessionRenameParams } from "../generated/protocol/SessionRenameParams";
import type { SessionStartParams } from "../generated/protocol/SessionStartParams";
import type { SessionStatus } from "../generated/protocol/SessionStatus";
import type { SettingsGetParams } from "../generated/protocol/SettingsGetParams";
import type { SettingsSetParams } from "../generated/protocol/SettingsSetParams";
import type { TerminalAttachResult } from "../generated/protocol/TerminalAttachResult";
import type { TerminalResizeParams } from "../generated/protocol/TerminalResizeParams";
import type { UsageBreakdown } from "../generated/protocol/UsageBreakdown";
import type { UsageSummary } from "../generated/protocol/UsageSummary";
import type { UsageSummaryParams } from "../generated/protocol/UsageSummaryParams";
import type { Workspace } from "../generated/protocol/Workspace";
import type { WorkspaceCreateParams } from "../generated/protocol/WorkspaceCreateParams";
import type { WorkspaceDeleteParams } from "../generated/protocol/WorkspaceDeleteParams";
import type { WorkspaceIdParams } from "../generated/protocol/WorkspaceIdParams";
import type { WorkspaceListParams } from "../generated/protocol/WorkspaceListParams";
import type { JsonValue } from "../generated/serde_json/JsonValue";

export type {
  AgentInfo,
  AgentKind,
  ApiStyle,
  AppliedFile,
  AuthStyle,
  BackupRestoreResult,
  BalanceQuery,
  CommitDraftResult,
  ConfigBackup,
  ConnectionState,
  DaemonEvent,
  DaemonInfo,
  DiffFile,
  DiffHunk,
  DiffLine,
  DiffLineKind,
  DiffScope,
  FileChangeKind,
  GitCommitInfo,
  GitCommitResult,
  GitDiffResult,
  GitFileChange,
  GitPushResult,
  GitStatus,
  JsonValue,
  ModelPrice,
  Notice,
  PrCreateResult,
  PrDraftResult,
  PresetCategory,
  Profile,
  ProfileApplyResult,
  ProfileEntry,
  Project,
  Provider,
  ProviderBalanceResult,
  ProviderLoginResult,
  ProviderPreset,
  ProviderTestResult,
  ReviewNote,
  ReviewNoteState,
  ReviewSendResult,
  Session,
  SessionStatus,
  UsageBreakdown,
  UsageSummary,
  Workspace,
};

type Empty = Record<string, never>;

/** Every daemon method: [params, result]. Keep in sync with norn-protocol. */
interface Methods {
  ping: [Empty, string];
  "daemon.info": [Empty, DaemonInfo];
  "daemon.shutdown": [Empty, null];
  "settings.get": [SettingsGetParams, JsonValue];
  "settings.set": [SettingsSetParams, null];
  "agent.list": [Empty, AgentInfo[]];
  "project.list": [Empty, Project[]];
  "project.add": [ProjectAddParams, Project];
  "project.remove": [IdParams, null];
  "workspace.list": [WorkspaceListParams, Workspace[]];
  "workspace.create": [WorkspaceCreateParams, Workspace];
  "workspace.archive": [IdParams, Workspace];
  "workspace.delete": [WorkspaceDeleteParams, null];
  "session.list": [SessionListParams, Session[]];
  "session.start": [SessionStartParams, Session];
  "session.stop": [IdParams, null];
  "session.rename": [SessionRenameParams, null];
  "session.remove": [IdParams, null];
  "terminal.resize": [TerminalResizeParams, null];
  "provider.presets": [Empty, ProviderPreset[]];
  "provider.list": [Empty, Provider[]];
  "provider.save": [ProviderSaveParams, Provider];
  "provider.delete": [IdParams, null];
  "provider.test": [ProviderTestParams, ProviderTestResult];
  "provider.balance": [IdParams, ProviderBalanceResult];
  "provider.login": [ProviderLoginParams, ProviderLoginResult];
  "provider.importAccount": [IdParams, Provider];
  "provider.logout": [IdParams, Provider];
  "profile.list": [Empty, Profile[]];
  "profile.save": [ProfileSaveParams, Profile];
  "profile.delete": [IdParams, null];
  "profile.apply": [IdParams, ProfileApplyResult];
  "backup.list": [BackupListParams, ConfigBackup[]];
  "backup.restore": [IdParams, BackupRestoreResult];
  "usage.summary": [UsageSummaryParams, UsageSummary];
  "usage.refresh": [Empty, UsageSummary];
  "pricing.list": [Empty, ModelPrice[]];
  "pricing.save": [PricingSaveParams, ModelPrice[]];
  "git.status": [WorkspaceIdParams, GitStatus];
  "git.diff": [GitDiffParams, GitDiffResult];
  "git.log": [GitLogParams, GitCommitInfo[]];
  "git.stage": [GitStageParams, GitStatus];
  "git.unstage": [GitStageParams, GitStatus];
  "git.commitDraft": [GitCommitDraftParams, CommitDraftResult];
  "git.commit": [GitCommitParams, GitCommitResult];
  "git.push": [GitPushParams, GitPushResult];
  "git.prDraft": [GitPrDraftParams, PrDraftResult];
  "git.prCreate": [GitPrCreateParams, PrCreateResult];
  "review.list": [ReviewListParams, ReviewNote[]];
  "review.add": [ReviewAddParams, ReviewNote];
  "review.update": [ReviewUpdateParams, ReviewNote];
  "review.delete": [IdParams, null];
  "review.sendToAgent": [ReviewSendParams, ReviewSendResult];
}

export function call<M extends keyof Methods>(method: M, params: Methods[M][0]): Promise<Methods[M][1]> {
  return invoke<Methods[M][1]>("rpc", { method, params });
}

/** Errors from the daemon arrive as strings like "rpc error -32010: <message>". */
export function errorMessage(err: unknown): string {
  const text = err instanceof Error ? err.message : String(err);
  return text.replace(/^rpc error -?\d+: /, "");
}

export function connectionState(): Promise<ConnectionState> {
  return invoke<ConnectionState>("connection_state");
}

export function onConnection(handler: (state: ConnectionState) => void): Promise<UnlistenFn> {
  return listen<ConnectionState>("norn://connection", (e) => handler(e.payload));
}

export function onDaemonEvent(handler: (event: DaemonEvent) => void): Promise<UnlistenFn> {
  return listen<DaemonEvent>("norn://event", (e) => handler(e.payload));
}

/** Fired when events were missed; refetch everything. */
export function onResync(handler: () => void): Promise<UnlistenFn> {
  return listen("norn://resync", () => handler());
}

// ------------------------------------------------------------- terminals

/** Attach to a terminal. `onData` gets a screen snapshot first, then live output. */
export function terminalAttach(
  terminalId: number,
  cols: number,
  rows: number,
  onData: (bytes: Uint8Array) => void,
): Promise<TerminalAttachResult> {
  const channel = new Channel<ArrayBuffer>();
  channel.onmessage = (buf) => onData(new Uint8Array(buf));
  return invoke<TerminalAttachResult>("terminal_attach", { terminalId, cols, rows, onData: channel });
}

export function terminalDetach(terminalId: number): Promise<void> {
  return invoke("terminal_detach", { terminalId });
}

export function terminalWrite(terminalId: number, data: string): Promise<void> {
  return invoke("terminal_write", { terminalId, data });
}

export function terminalResize(terminalId: number, cols: number, rows: number): Promise<null> {
  return call("terminal.resize", { terminalId, cols, rows });
}

export const isTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
