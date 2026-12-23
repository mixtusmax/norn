// App state fed by daemon events. One small external store; components read
// only the slice they need through `useStore`.

import { useSyncExternalStore } from "react";

import type { SettingsChanged } from "../generated/protocol/SettingsChanged";
import {
  call,
  connectionState,
  isTauri,
  onConnection,
  onDaemonEvent,
  onResync,
  type ConnectionState,
  type JsonValue,
} from "./norn";

export type Settings = Record<string, JsonValue>;

export interface AppState {
  connection: ConnectionState;
  settings: Settings;
}

let state: AppState = {
  connection: isTauri
    ? { state: "connecting" }
    : { state: "disconnected", error: "Not running inside the Norn app", retryInMs: 0 },
  settings: {},
};
const listeners = new Set<() => void>();

function update(patch: Partial<AppState>) {
  state = { ...state, ...patch };
  for (const l of listeners) l();
}

export function useStore<T>(select: (s: AppState) => T): T {
  return useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    () => select(state),
  );
}

async function refetch() {
  const all = await call("settings.get", {});
  if (all && typeof all === "object" && !Array.isArray(all)) {
    update({ settings: all as Settings });
  }
}

export async function setSetting(key: string, value: JsonValue) {
  // Optimistic; the daemon's settings.changed event confirms it.
  const settings = { ...state.settings };
  if (value === null) delete settings[key];
  else settings[key] = value;
  update({ settings });
  try {
    await call("settings.set", { key, value });
  } catch (err) {
    console.error("settings.set failed", err);
    void refetch();
  }
}

let started = false;

/** Wires the store to the bridge. Call once at startup. */
export async function startStore() {
  if (started || !isTauri) return;
  started = true;
  await onConnection((connection) => {
    update({ connection });
    if (connection.state === "connected") void refetch();
  });
  await onResync(() => void refetch());
  await onDaemonEvent((event) => {
    if (event.topic === "settings.changed") {
      const { key, value } = event.data as unknown as SettingsChanged;
      const settings = { ...state.settings };
      if (value === null) delete settings[key];
      else settings[key] = value as JsonValue;
      update({ settings });
    }
  });
  // The bridge may have connected before we subscribed.
  const connection = await connectionState();
  update({ connection });
  if (connection.state === "connected") await refetch();
}
