import { useEffect, useState } from "react";

import { useT } from "../i18n";
import { addProject } from "../lib/actions";
import { useStore } from "../lib/store";
import { ConnectionDot } from "./StatusBar";
import { Button, Icon } from "./ui";

function formatUptime(ms: number) {
  const s = Math.max(0, Math.floor(ms / 1000));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const sec = s % 60;
  return h > 0 ? `${h}h ${m}m ${sec}s` : m > 0 ? `${m}m ${sec}s` : `${sec}s`;
}

/** Re-renders every second while mounted. */
function useNow() {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const id = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(id);
  }, []);
  return now;
}

function Row({ label, value, mono = false }: { label: string; value: string; mono?: boolean }) {
  return (
    <div className="flex items-baseline gap-4 py-1.5">
      <dt className="w-24 shrink-0 text-muted">{label}</dt>
      <dd className={`selectable min-w-0 truncate ${mono ? "font-mono text-[12px]" : ""}`} title={value}>
        {value}
      </dd>
    </div>
  );
}

export function HomeView() {
  const t = useT();
  const conn = useStore((s) => s.connection);
  const agents = useStore((s) => s.agents);
  const hasProjects = useStore((s) => Object.keys(s.projects).length > 0);
  const now = useNow();

  return (
    <div className="mx-auto flex w-full max-w-2xl flex-col gap-8 px-8 py-12">
      <header>
        <h1 className="text-2xl font-semibold tracking-tight">{t("home.title")}</h1>
        <p className="mt-1 text-muted">{t("home.subtitle")}</p>
      </header>

      <section className="rounded-lg border border-line bg-panel">
        <div className="flex items-center gap-2 border-b border-line px-4 py-2.5 font-medium">
          <ConnectionDot />
          {t("home.daemon")}
          {conn.state === "connected" && (
            <span className="ml-auto text-[11px] font-normal text-muted">
              {conn.startedDaemon ? t("home.started") : t("home.reused")}
            </span>
          )}
        </div>
        {conn.state === "connected" ? (
          <dl className="px-4 py-2">
            <Row label={t("home.version")} value={`nornd ${conn.info.version} · protocol ${conn.info.protocol}`} />
            <Row label={t("home.pid")} value={String(conn.info.pid)} mono />
            <Row label={t("home.uptime")} value={formatUptime(now - conn.info.startedAtMs)} />
            <Row label={t("home.clients")} value={String(conn.info.clients)} />
            <Row label={t("home.socket")} value={conn.info.socketPath} mono />
            <Row label={t("home.data")} value={conn.info.dataDir} mono />
          </dl>
        ) : (
          <p className="px-4 py-4 text-muted">
            {conn.state === "disconnected" ? <span className="selectable text-err">{conn.error}</span> : t("home.waiting")}
          </p>
        )}
      </section>

      {!hasProjects && conn.state === "connected" && (
        <section className="flex items-center gap-4 rounded-lg border border-dashed border-line px-5 py-4">
          <p className="flex-1 leading-relaxed text-muted">{t("home.getStarted")}</p>
          <Button variant="primary" onClick={() => void addProject()}>
            {Icon.folder}
            {t("sidebar.addProject")}
          </Button>
        </section>
      )}

      {agents.length > 0 && (
        <section className="rounded-lg border border-line bg-panel">
          <div className="border-b border-line px-4 py-2.5 font-medium">{t("home.agents")}</div>
          <ul className="divide-y divide-line">
            {agents.map((a) => (
              <li key={a.kind} className="flex items-center gap-3 px-4 py-2.5">
                <span className={`size-2 rounded-full ${a.installed ? "bg-ok" : "border border-muted/60"}`} aria-hidden />
                <span className="w-28 font-medium">{a.displayName}</span>
                <span className="selectable min-w-0 flex-1 truncate text-[12px] text-muted" title={a.path ?? undefined}>
                  {a.installed ? (a.version ?? a.path) : t("home.agentMissing")}
                </span>
                {a.statusHooks && a.installed && <span className="text-[11px] text-muted">{t("home.hooksOn")}</span>}
              </li>
            ))}
          </ul>
        </section>
      )}
    </div>
  );
}
