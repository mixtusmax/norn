// User actions shared by several components. Errors are shown in a native
// dialog so every caller gets the same behavior.

import { confirm, message, open } from "@tauri-apps/plugin-dialog";

import {
  call,
  errorMessage,
  type AgentKind,
  type Profile,
  type ProfileApplyResult,
  type Provider,
  type Session,
  type Workspace,
} from "./norn";
import { selectWorkspace, showSession } from "./store";

export async function reportError(err: unknown) {
  await message(errorMessage(err), { title: "Norn", kind: "error" });
}

/** Folder picker, then `project.add`; selects the project's main workspace. */
export async function addProject() {
  const dir = await open({ directory: true, multiple: false });
  if (typeof dir !== "string") return;
  try {
    const project = await call("project.add", { path: dir });
    const workspaces = await call("workspace.list", { projectId: project.id, includeArchived: false });
    const main = workspaces.find((w) => w.kind === "main");
    if (main) selectWorkspace(main.id);
  } catch (err) {
    await reportError(err);
  }
}

export async function removeProject(id: string, question: string) {
  if (!(await confirm(question, { title: "Norn", kind: "warning" }))) return;
  try {
    await call("project.remove", { id });
  } catch (err) {
    await reportError(err);
  }
}

export async function archiveWorkspace(w: Workspace) {
  try {
    await call("workspace.archive", { id: w.id });
  } catch (err) {
    await reportError(err);
  }
}

export async function deleteWorkspace(w: Workspace, question: string, dirtyQuestion: string) {
  if (!(await confirm(question, { title: "Norn", kind: "warning" }))) return;
  try {
    await call("workspace.delete", { id: w.id, force: false });
  } catch (err) {
    if (errorMessage(err).includes("uncommitted")) {
      if (await confirm(dirtyQuestion, { title: "Norn", kind: "warning" })) {
        try {
          await call("workspace.delete", { id: w.id, force: true });
        } catch (err2) {
          await reportError(err2);
        }
      }
    } else {
      await reportError(err);
    }
  }
}

export async function startSession(
  workspaceId: string,
  agent: AgentKind,
  resumeSessionId?: string,
  profileId?: string,
) {
  try {
    const session = await call("session.start", {
      workspaceId,
      agent,
      cols: 120,
      rows: 32,
      ...(resumeSessionId ? { resumeSessionId } : {}),
      ...(profileId ? { profileId } : {}),
    });
    showSession(session);
  } catch (err) {
    await reportError(err);
  }
}

export async function applyProfile(profile: Profile): Promise<ProfileApplyResult | null> {
  try {
    return await call("profile.apply", { id: profile.id });
  } catch (err) {
    await reportError(err);
    return null;
  }
}

export async function deleteProvider(provider: Provider, question: string): Promise<boolean> {
  if (!(await confirm(question, { title: "Norn", kind: "warning" }))) return false;
  try {
    await call("provider.delete", { id: provider.id });
    return true;
  } catch (err) {
    await reportError(err);
    return false;
  }
}

export async function deleteProfile(profile: Profile, question: string): Promise<boolean> {
  if (!(await confirm(question, { title: "Norn", kind: "warning" }))) return false;
  try {
    await call("profile.delete", { id: profile.id });
    return true;
  } catch (err) {
    await reportError(err);
    return false;
  }
}

export async function stopSession(s: Session, question: string) {
  if (!(await confirm(question, { title: "Norn", kind: "warning" }))) return;
  try {
    await call("session.stop", { id: s.id });
  } catch (err) {
    await reportError(err);
  }
}

export async function removeSession(s: Session) {
  try {
    await call("session.remove", { id: s.id });
  } catch (err) {
    await reportError(err);
  }
}

/** Sessions of a workspace, oldest first. */
export function sessionsOf(sessions: Record<string, Session>, workspaceId: string): Session[] {
  return Object.values(sessions)
    .filter((s) => s.workspaceId === workspaceId)
    .sort((a, b) => a.createdAtMs - b.createdAtMs);
}
