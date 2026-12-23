import { useT } from "../i18n";
import { useStore } from "../lib/store";

export function ConnectionDot({ className = "" }: { className?: string }) {
  const state = useStore((s) => s.connection.state);
  const color = state === "connected" ? "bg-ok" : state === "connecting" ? "bg-warn animate-pulse" : "bg-err";
  return <span className={`inline-block size-2 rounded-full ${color} ${className}`} aria-hidden />;
}

export function StatusBar() {
  const t = useT();
  const conn = useStore((s) => s.connection);

  let label: string;
  switch (conn.state) {
    case "connected":
      label = `${t("conn.connected")} · nornd ${conn.info.version} · pid ${conn.info.pid}`;
      break;
    case "connecting":
      label = t("conn.connecting");
      break;
    case "disconnected":
      label =
        conn.retryInMs > 0
          ? `${t("conn.disconnected")} · ${t("conn.retry", { s: Math.ceil(conn.retryInMs / 1000) })}`
          : t("conn.disconnected");
      break;
  }

  return (
    <footer className="flex h-7 shrink-0 items-center gap-2 border-t border-line bg-panel px-3 text-[11px] text-muted">
      <ConnectionDot />
      <span title={conn.state === "disconnected" ? conn.error : undefined}>{label}</span>
      <span className="ml-auto font-mono">v{__APP_VERSION__}</span>
    </footer>
  );
}
