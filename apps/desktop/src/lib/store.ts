// App state fed by daemon events. One small external store; components read
// only the slice they need through `useStore` (select existing references,
// never build new objects in a selector).

import { useSyncExternalStore } from "react";

import type { SettingsChanged } from "../generated/protocol/SettingsChanged";
import {
  call,
  connectionState,
  isTauri,
  onConnection,
  onDaemonEvent,
  onResync,
  type AgentInfo,
  type ConnectionState,
  type JsonValue,
  type Notice,
  type Profile,
  type Project,
  type Provider,
  type ProviderPreset,
  type Session,
  type UsageSummary,
  type Workspace,
} from "./norn";

export type Settings = Record<string, JsonValue>;
type ById<T> = Record<string, T>;

export interface Layout {
  /** Session shown in the main pane. */
  active?: string;
  /** Session shown in the split pane, if split. */
  split?: string;
}

export interface AppState {
  connection: ConnectionState;
  /** Bumped on every (re)connect; terminals re-attach when it changes. */
  epoch: number;
  settings: Settings;
  agents: AgentInfo[];
  projects: ById<Project>;
  workspaces: ById<Workspace>;
  sessions: ById<Session>;
  presets: ProviderPreset[];
  providers: ById<Provider>;
  profiles: ById<Profile>;
  usage: UsageSummary | null;
  /** Bumped when `git.status` events arrive for a workspace. */
  gitTick: Record<string, number>;
  /** Bumped when `review.*` events arrive for a workspace. */
  reviewTick: Record<string, number>;
  /** Selected workspace, or null for the overview. */
  selected: string | null;
  layouts: ById<Layout>;
}

const SELECTED_KEY = "norn.selectedWorkspace";

let state: AppState = {
  connection: isTauri
    ? { state: "connecting" }
    : { state: "disconnected", error: "Not running inside the Norn app", retryInMs: 0 },
  epoch: 0,
  settings: {},
  agents: [],
  projects: {},
  workspaces: {},
  sessions: {},
  presets: [],
  providers: {},
  profiles: {},
  usage: null,
  gitTick: {},
  reviewTick: {},
  selected: localStorage.getItem(SELECTED_KEY),
  layouts: {},
};
const listeners = new Set<() => void>();

function update(patch: Partial<AppState>) {
  state = { ...state, ...patch };
  for (const l of listeners) l();
}

export function getState(): AppState {
  return state;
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

function byId<T extends { id: string }>(items: T[]): ById<T> {
  return Object.fromEntries(items.map((i) => [i.id, i]));
}

function without<T>(map: ById<T>, id: string): ById<T> {
  const next = { ...map };
  delete next[id];
  return next;
}

// ------------------------------------------------------------- actions

export function selectWorkspace(id: string | null) {
  if (id) localStorage.setItem(SELECTED_KEY, id);
  else localStorage.removeItem(SELECTED_KEY);
  update({ selected: id });
}

export function setLayout(workspaceId: string, patch: Partial<Layout>) {
  const current = state.layouts[workspaceId] ?? {};
  update({ layouts: { ...state.layouts, [workspaceId]: { ...current, ...patch } } });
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
    void refetchAll();
  }
}

/** Puts a freshly started session on screen. */
export function showSession(session: Session) {
  update({ sessions: { ...state.sessions, [session.id]: session } });
  setLayout(session.workspaceId, { active: session.id });
  selectWorkspace(session.workspaceId);
}

export async function refreshAgents() {
  update({ agents: await call("agent.list", {}) });
}

export async function refreshUsage(days = 7) {
  await call("usage.refresh", {});
  const usage = await call("usage.summary", { days });
  update({ usage });
  return usage;
}

// ------------------------------------------------------------- sync

async function refetchAll() {
  const [settings, projects, workspaces, sessions, presets, providers, profiles, usage] = await Promise.all([
    call("settings.get", {}),
    call("project.list", {}),
    call("workspace.list", { includeArchived: false }),
    call("session.list", {}),
    call("provider.presets", {}),
    call("provider.list", {}),
    call("profile.list", {}),
    call("usage.summary", { days: 7 }),
  ]);
  const patch: Partial<AppState> = {
    projects: byId(projects),
    workspaces: byId(workspaces),
    sessions: byId(sessions),
    presets,
    providers: byId(providers),
    profiles: byId(profiles),
    usage,
  };
  if (settings && typeof settings === "object" && !Array.isArray(settings)) patch.settings = settings as Settings;
  if (state.selected && !patch.workspaces?.[state.selected]) {
    localStorage.removeItem(SELECTED_KEY);
    patch.selected = null;
  }
  update(patch);
  void refreshAgents();
}

const noticeHandlers = new Set<(n: Notice) => void>();

/** Subscribe to `notify` events from the daemon. */
export function onNotice(handler: (n: Notice) => void): () => void {
  noticeHandlers.add(handler);
  return () => noticeHandlers.delete(handler);
}

function applyEvent(topic: string, data: unknown) {
  switch (topic) {
    case "settings.changed": {
      const { key, value } = data as SettingsChanged;
      const settings = { ...state.settings };
      if (value === null) delete settings[key];
      else settings[key] = value as JsonValue;
      update({ settings });
      break;
    }
    case "project.changed": {
      const p = data as Project;
      update({ projects: { ...state.projects, [p.id]: p } });
      break;
    }
    case "project.removed":
      update({ projects: without(state.projects, (data as { id: string }).id) });
      break;
    case "workspace.changed": {
      const w = data as Workspace;
      if (w.state === "archived") {
        update({ workspaces: without(state.workspaces, w.id) });
        if (state.selected === w.id) selectWorkspace(null);
      } else {
        update({ workspaces: { ...state.workspaces, [w.id]: w } });
      }
      break;
    }
    case "workspace.removed": {
      const id = (data as { id: string }).id;
      update({ workspaces: without(state.workspaces, id) });
      if (state.selected === id) selectWorkspace(null);
      break;
    }
    case "session.changed": {
      const s = data as Session;
      update({ sessions: { ...state.sessions, [s.id]: s } });
      break;
    }
    case "session.removed":
      update({ sessions: without(state.sessions, (data as { id: string }).id) });
      break;
    case "provider.changed": {
      const p = data as Provider;
      update({ providers: { ...state.providers, [p.id]: p } });
      break;
    }
    case "provider.removed":
      update({ providers: without(state.providers, (data as { id: string }).id) });
      break;
    case "profile.changed": {
      const pr = data as Profile;
      update({ profiles: { ...state.profiles, [pr.id]: pr } });
      break;
    }
    case "profile.removed":
      update({ profiles: without(state.profiles, (data as { id: string }).id) });
      break;
    case "usage.updated":
      update({ usage: data as UsageSummary });
      break;
    case "git.status": {
      const wsId = (data as { workspaceId?: string }).workspaceId;
      if (wsId) update({ gitTick: { ...state.gitTick, [wsId]: (state.gitTick[wsId] ?? 0) + 1 } });
      break;
    }
    case "review.changed":
    case "review.removed": {
      const wsId = (data as { workspaceId?: string }).workspaceId;
      if (wsId) update({ reviewTick: { ...state.reviewTick, [wsId]: (state.reviewTick[wsId] ?? 0) + 1 } });
      break;
    }
    case "notify":
      for (const h of noticeHandlers) h(data as Notice);
      break;
  }
}

let started = false;

/** Wires the store to the bridge. Call once at startup. */
export async function startStore() {
  if (started || !isTauri) return;
  started = true;
  await onConnection((connection) => {
    if (connection.state === "connected") {
      update({ connection, epoch: state.epoch + 1 });
      void refetchAll();
    } else {
      update({ connection });
    }
  });
  await onResync(() => void refetchAll());
  await onDaemonEvent((event) => applyEvent(event.topic, event.data));
  // The bridge may have connected before we subscribed.
  const connection = await connectionState();
  if (connection.state === "connected") {
    update({ connection, epoch: state.epoch + 1 });
    await refetchAll();
  } else {
    update({ connection });
  }
}
