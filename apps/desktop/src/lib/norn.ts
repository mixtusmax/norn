// Typed access to nornd through the Tauri bridge (src-tauri/src/bridge.rs).

import { Channel, invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

import type { ConnectionState } from "../generated/desktop/ConnectionState";
import type { AgentInfo } from "../generated/protocol/AgentInfo";
import type { AgentKind } from "../generated/protocol/AgentKind";
import type { DaemonInfo } from "../generated/protocol/DaemonInfo";
import type { Event as DaemonEvent } from "../generated/protocol/Event";
import type { IdParams } from "../generated/protocol/IdParams";
import type { Notice } from "../generated/protocol/Notice";
import type { Project } from "../generated/protocol/Project";
import type { ProjectAddParams } from "../generated/protocol/ProjectAddParams";
import type { Session } from "../generated/protocol/Session";
import type { SessionListParams } from "../generated/protocol/SessionListParams";
import type { SessionRenameParams } from "../generated/protocol/SessionRenameParams";
import type { SessionStartParams } from "../generated/protocol/SessionStartParams";
import type { SessionStatus } from "../generated/protocol/SessionStatus";
import type { SettingsGetParams } from "../generated/protocol/SettingsGetParams";
import type { SettingsSetParams } from "../generated/protocol/SettingsSetParams";
import type { TerminalAttachResult } from "../generated/protocol/TerminalAttachResult";
import type { TerminalResizeParams } from "../generated/protocol/TerminalResizeParams";
import type { Workspace } from "../generated/protocol/Workspace";
import type { WorkspaceCreateParams } from "../generated/protocol/WorkspaceCreateParams";
import type { WorkspaceDeleteParams } from "../generated/protocol/WorkspaceDeleteParams";
import type { WorkspaceListParams } from "../generated/protocol/WorkspaceListParams";
import type { JsonValue } from "../generated/serde_json/JsonValue";

export type {
  AgentInfo,
  AgentKind,
  ConnectionState,
  DaemonEvent,
  DaemonInfo,
  JsonValue,
  Notice,
  Project,
  Session,
  SessionStatus,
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
