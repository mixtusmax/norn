// Typed access to nornd through the Tauri bridge (src-tauri/src/bridge.rs).

import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

import type { ConnectionState } from "../generated/desktop/ConnectionState";
import type { DaemonInfo } from "../generated/protocol/DaemonInfo";
import type { Event as DaemonEvent } from "../generated/protocol/Event";
import type { SettingsGetParams } from "../generated/protocol/SettingsGetParams";
import type { SettingsSetParams } from "../generated/protocol/SettingsSetParams";
import type { JsonValue } from "../generated/serde_json/JsonValue";

export type { ConnectionState, DaemonEvent, DaemonInfo, JsonValue };

type Empty = Record<string, never>;

/** Every daemon method: [params, result]. Keep in sync with norn-protocol `methods`. */
interface Methods {
  ping: [Empty, string];
  "daemon.info": [Empty, DaemonInfo];
  "daemon.shutdown": [Empty, null];
  "settings.get": [SettingsGetParams, JsonValue];
  "settings.set": [SettingsSetParams, null];
}

export function call<M extends keyof Methods>(method: M, params: Methods[M][0]): Promise<Methods[M][1]> {
  return invoke<Methods[M][1]>("rpc", { method, params });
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

export const isTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
