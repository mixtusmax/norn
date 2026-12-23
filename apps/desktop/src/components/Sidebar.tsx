import nornMark from "../assets/norn-mark.png";
import { useT } from "../i18n";
import type { MessageKey } from "../i18n/en";

export type View = "home" | "settings";

const items: { view: View; label: MessageKey; icon: React.ReactNode }[] = [
  {
    view: "home",
    label: "nav.home",
    icon: (
      <svg viewBox="0 0 16 16" className="size-4" fill="none" stroke="currentColor" strokeWidth="1.4">
        <path d="M2.5 7 8 2.5 13.5 7v6.5h-4v-4h-3v4h-4z" strokeLinejoin="round" />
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

export function Sidebar({ view, onSelect }: { view: View; onSelect: (v: View) => void }) {
  const t = useT();
  return (
    <aside className="flex w-56 shrink-0 flex-col border-r border-line bg-panel">
      <div className="flex h-12 items-center gap-2 px-3 text-[15px] font-semibold tracking-tight">
        <img src={nornMark} alt="" className="size-7" draggable={false} />
        Norn
      </div>

      <nav className="flex flex-col gap-0.5 px-2">
        {items.map((item) => {
          const active = item.view === view;
          return (
            <button
              key={item.view}
              type="button"
              onClick={() => onSelect(item.view)}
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

      <div className="mt-6 px-4 text-[11px] font-medium text-muted">{t("sidebar.projects")}</div>
      <p className="mt-2 px-4 text-[12px] leading-relaxed text-muted/80">{t("sidebar.projectsEmpty")}</p>
    </aside>
  );
}
