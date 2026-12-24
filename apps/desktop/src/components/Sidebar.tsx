import { useEffect, useMemo, useRef, useState } from "react";

import nornMark from "../assets/norn-mark.png";
import { useT } from "../i18n";
import type { MessageKey } from "../i18n/en";
import { addProject, applyProfile, archiveWorkspace, deleteWorkspace, removeProject } from "../lib/actions";
import type { Project, Workspace } from "../lib/norn";
import { selectWorkspace, useStore } from "../lib/store";
import { NewWorkspaceDialog } from "./NewWorkspaceDialog";
import { Icon, IconButton, StatusDot, mostUrgent } from "./ui";

export type View = "home" | "providers" | "settings" | "workspace";

const nav: { view: Exclude<View, "workspace">; label: MessageKey; icon: React.ReactNode }[] = [
  {
    view: "home",
    label: "nav.home",
    icon: (
      <svg viewBox="0 0 16 16" className="size-4" fill="none" stroke="currentColor" strokeWidth="1.4">
        <rect x="2.5" y="2.5" width="4.5" height="4.5" rx="1" />
        <rect x="9" y="2.5" width="4.5" height="4.5" rx="1" />
        <rect x="2.5" y="9" width="4.5" height="4.5" rx="1" />
        <rect x="9" y="9" width="4.5" height="4.5" rx="1" />
      </svg>
    ),
  },
  {
    view: "providers",
    label: "nav.providers",
    icon: (
      <svg viewBox="0 0 16 16" className="size-4" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round">
        <path d="M3 5h10M10.5 2.5 13 5l-2.5 2.5M13 11H3M5.5 8.5 3 11l2.5 2.5" />
      </svg>
    ),
  },
  {
    view: "settings",
    label: "nav.settings",
    icon: (
      <svg viewBox="0 0 16 16" className="size-4" fill="none" stroke="currentColor" strokeWidth="1.4">
        <circle cx="8" cy="8" r="2.2" />
        <path d="M8 1.8v2M8 12.2v2M1.8 8h2M12.2 8h2M3.6 3.6 5 5M11 11l1.4 1.4M3.6 12.4 5 11M11 5l1.4-1.4" strokeLinecap="round" />
      </svg>
    ),
  },
];

export function Sidebar({ view, onNavigate }: { view: View; onNavigate: (v: View) => void }) {
  const t = useT();
  const projects = useStore((s) => s.projects);
  const workspaces = useStore((s) => s.workspaces);
  const connected = useStore((s) => s.connection.state === "connected");
  const [newWsFor, setNewWsFor] = useState<Project | null>(null);

  const sortedProjects = useMemo(
    () => Object.values(projects).sort((a, b) => a.name.localeCompare(b.name)),
    [projects],
  );

  return (
    <aside className="flex w-64 shrink-0 flex-col border-r border-line bg-panel">
      <div className="flex h-12 shrink-0 items-center gap-2 px-3 text-[15px] font-semibold tracking-tight">
        <img src={nornMark} alt="" className="size-7" draggable={false} />
        Norn
      </div>

      <nav className="flex flex-col gap-0.5 px-2">
        {nav.map((item) => {
          const active = item.view === view;
          return (
            <button
              key={item.view}
              type="button"
              onClick={() => onNavigate(item.view)}
              aria-current={active ? "page" : undefined}
              className={`flex h-8 items-center gap-2.5 rounded-md px-2.5 text-left transition-colors ${
                active ? "bg-raised text-fg" : "text-muted hover:bg-raised/60 hover:text-fg"
              }`}
            >
              {item.icon}
              {t(item.label)}
            </button>
          );
        })}
      </nav>

      <div className="mt-5 flex items-center px-4 pr-2">
        <span className="text-[11px] font-medium text-muted">{t("sidebar.projects")}</span>
        <IconButton label={t("sidebar.addProject")} className="ml-auto" disabled={!connected} onClick={() => void addProject()}>
          {Icon.plus}
        </IconButton>
      </div>

      <div className="mt-1 min-h-0 flex-1 overflow-y-auto px-2 pb-3">
        {sortedProjects.length === 0 && <p className="px-2 py-2 text-[12px] text-muted">{t("sidebar.noProjects")}</p>}
        {sortedProjects.map((p) => (
          <ProjectNode
            key={p.id}
            project={p}
            workspaces={Object.values(workspaces).filter((w) => w.projectId === p.id)}
            view={view}
            onOpen={(w) => {
              selectWorkspace(w.id);
              onNavigate("workspace");
            }}
            onNewWorkspace={() => setNewWsFor(p)}
          />
        ))}
      </div>

      <ProfileSwitcher onManage={() => onNavigate("providers")} />

      {newWsFor && (
        <NewWorkspaceDialog
          project={newWsFor}
          onClose={() => setNewWsFor(null)}
          onCreated={(w) => {
            setNewWsFor(null);
            selectWorkspace(w.id);
            onNavigate("workspace");
          }}
        />
      )}
    </aside>
  );
}

function ProjectNode({
  project,
  workspaces,
  view,
  onOpen,
  onNewWorkspace,
}: {
  project: Project;
  workspaces: Workspace[];
  view: View;
  onOpen: (w: Workspace) => void;
  onNewWorkspace: () => void;
}) {
  const t = useT();
  const [open, setOpen] = useState(true);
  const sorted = [...workspaces].sort((a, b) =>
    a.kind === b.kind ? a.createdAtMs - b.createdAtMs : a.kind === "main" ? -1 : 1,
  );
  return (
    <div className="mt-1">
      <div className="group flex h-7 items-center gap-1 rounded-md pl-1 pr-1 hover:bg-raised/50">
        <button
          type="button"
          onClick={() => setOpen(!open)}
          className="flex min-w-0 flex-1 items-center gap-1 text-left font-medium"
          aria-expanded={open}
        >
          <span className={`text-muted transition-transform ${open ? "rotate-90" : ""}`}>{Icon.chevron}</span>
          <span className="truncate">{project.name}</span>
        </button>
        <span className="flex opacity-0 transition-opacity group-hover:opacity-100 focus-within:opacity-100">
          {project.isGit && (
            <IconButton label={t("sidebar.newWorkspace")} onClick={onNewWorkspace}>
              {Icon.plus}
            </IconButton>
          )}
          <IconButton
            label={t("sidebar.removeProject")}
            onClick={() => void removeProject(project.id, t("project.removeConfirm", { name: project.name }))}
          >
            {Icon.close}
          </IconButton>
        </span>
      </div>
      {open && sorted.map((w) => <WorkspaceRow key={w.id} workspace={w} view={view} onOpen={() => onOpen(w)} />)}
    </div>
  );
}

function WorkspaceRow({ workspace: w, view, onOpen }: { workspace: Workspace; view: View; onOpen: () => void }) {
  const t = useT();
  const selected = useStore((s) => s.selected === w.id) && view === "workspace";
  const sessions = useStore((s) => s.sessions);
  const status = mostUrgent(
    Object.values(sessions)
      .filter((s) => s.workspaceId === w.id && s.status !== "exited")
      .map((s) => s.status),
  );
  const label = w.kind === "main" ? t("sidebar.mainWorkspace") : w.name;
  return (
    <div
      className={`group ml-4 flex h-8 items-center gap-2 rounded-md pl-2 pr-1 transition-colors ${
        selected ? "bg-raised text-fg" : "text-muted hover:bg-raised/50 hover:text-fg"
      }`}
    >
      <button type="button" onClick={onOpen} className="flex min-w-0 flex-1 items-center gap-2 text-left">
        <StatusDot status={status} />
        <span className="min-w-0 flex-1 truncate">{label}</span>
        {w.branch && w.kind === "worktree" && (
          <span className="max-w-24 truncate font-mono text-[10.5px] text-muted/80 group-hover:hidden">{w.branch.replace(/^norn\//, "")}</span>
        )}
      </button>
      {w.kind === "worktree" && (
        <span className="hidden group-hover:flex">
          <IconButton label={t("sidebar.archive")} onClick={() => void archiveWorkspace(w)}>
            <svg viewBox="0 0 16 16" className="size-3.5" fill="none" stroke="currentColor" strokeWidth="1.5">
              <path d="M2.5 4h11v2.5h-11zM3.5 6.5v6h9v-6M6.5 9h3" strokeLinejoin="round" strokeLinecap="round" />
            </svg>
          </IconButton>
          <IconButton
            label={t("sidebar.delete")}
            onClick={() =>
              void deleteWorkspace(
                w,
                t("ws.deleteConfirm", { name: w.name, branch: w.branch ?? "" }),
                t("ws.dirtyConfirm", { name: w.name }),
              )
            }
          >
            {Icon.close}
          </IconButton>
        </span>
      )}
    </div>
  );
}

/** Quick profile switcher anchored at the bottom of the sidebar (design 16.1). */
function ProfileSwitcher({ onManage }: { onManage: () => void }) {
  const t = useT();
  const profilesMap = useStore((s) => s.profiles);
  const connected = useStore((s) => s.connection.state === "connected");
  const [open, setOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const ref = useRef<HTMLDivElement>(null);

  const profiles = useMemo(
    () =>
      Object.values(profilesMap).sort((a, b) =>
        a.isActive === b.isActive ? a.name.localeCompare(b.name) : a.isActive ? -1 : 1,
      ),
    [profilesMap],
  );
  const active = profiles.find((p) => p.isActive);

  useEffect(() => {
    if (!open) return;
    const close = (e: MouseEvent) => !ref.current?.contains(e.target as Node) && setOpen(false);
    window.addEventListener("mousedown", close);
    return () => window.removeEventListener("mousedown", close);
  }, [open]);

  return (
    <div ref={ref} className="relative border-t border-line p-2">
      <button
        type="button"
        disabled={!connected || busy}
        onClick={() => setOpen(!open)}
        aria-expanded={open}
        className="flex h-8 w-full items-center gap-2 rounded-md px-2 text-left text-[12px] text-muted transition-colors hover:bg-raised hover:text-fg disabled:opacity-50"
      >
        <span className={`size-1.5 shrink-0 rounded-full ${active ? "bg-ok" : "bg-muted/50"}`} />
        <span className="min-w-0 flex-1 truncate">
          {busy ? t("profiles.applying") : (active?.name ?? t("sidebar.noProfile"))}
        </span>
        <span className="rotate-90 text-muted">{Icon.chevron}</span>
      </button>
      {open && (
        <div className="absolute inset-x-2 bottom-11 z-30 rounded-md border border-line bg-panel p-1 shadow-lg">
          <div className="px-2 py-1 text-[10.5px] font-medium text-muted">{t("sidebar.profile")}</div>
          {profiles.map((p) => (
            <button
              key={p.id}
              type="button"
              onClick={async () => {
                setOpen(false);
                setBusy(true);
                try {
                  await applyProfile(p);
                } finally {
                  setBusy(false);
                }
              }}
              className="flex w-full items-center gap-2 rounded px-2 py-1.5 text-left text-[12px] hover:bg-raised"
            >
              <span className={`size-1.5 shrink-0 rounded-full ${p.isActive ? "bg-ok" : "bg-transparent"}`} />
              <span className="min-w-0 flex-1 truncate">{p.name}</span>
              {p.isActive && <span className="text-[10.5px] text-ok">{t("profiles.active")}</span>}
            </button>
          ))}
          <div className="my-1 border-t border-line" />
          <button
            type="button"
            onClick={() => {
              setOpen(false);
              onManage();
            }}
            className="w-full rounded px-2 py-1.5 text-left text-[12px] text-muted hover:bg-raised hover:text-fg"
          >
            {t("sidebar.manageProfiles")}
          </button>
        </div>
      )}
    </div>
  );
}
