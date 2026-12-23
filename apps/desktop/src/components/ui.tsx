// Small shared UI pieces: status dots, buttons, icons, modal.

import { useEffect, useRef, type ButtonHTMLAttributes, type ReactNode } from "react";

import type { SessionStatus } from "../lib/norn";

/** Urgency order for summarizing several sessions into one dot. */
const RANK: Record<SessionStatus, number> = { waiting_input: 4, working: 3, starting: 2, idle: 1, exited: 0 };

export function mostUrgent(statuses: SessionStatus[]): SessionStatus | null {
  return statuses.reduce<SessionStatus | null>((a, b) => (a === null || RANK[b] > RANK[a] ? b : a), null);
}

export function StatusDot({ status, className = "" }: { status: SessionStatus | null; className?: string }) {
  if (status === null) return <span className={`inline-block size-2 ${className}`} aria-hidden />;
  const style: Record<SessionStatus, string> = {
    waiting_input: "bg-warn ring-2 ring-warn/30",
    working: "bg-accent animate-pulse",
    starting: "bg-muted animate-pulse",
    idle: "bg-ok",
    exited: "border border-muted/60",
  };
  return <span className={`inline-block size-2 shrink-0 rounded-full ${style[status]} ${className}`} aria-hidden />;
}

type ButtonProps = ButtonHTMLAttributes<HTMLButtonElement> & { variant?: "primary" | "ghost" | "danger" };

export function Button({ variant = "ghost", className = "", ...rest }: ButtonProps) {
  const look = {
    primary: "bg-accent text-accent-fg hover:brightness-110",
    ghost: "border border-line bg-panel hover:bg-raised",
    danger: "bg-err text-white hover:brightness-110",
  }[variant];
  return (
    <button
      type="button"
      className={`inline-flex h-8 items-center justify-center gap-1.5 rounded-md px-3 font-medium transition disabled:pointer-events-none disabled:opacity-50 ${look} ${className}`}
      {...rest}
    />
  );
}

export function IconButton({ label, className = "", ...rest }: ButtonHTMLAttributes<HTMLButtonElement> & { label: string }) {
  return (
    <button
      type="button"
      title={label}
      aria-label={label}
      className={`inline-flex size-6 items-center justify-center rounded text-muted transition-colors hover:bg-raised hover:text-fg ${className}`}
      {...rest}
    />
  );
}

const svg = (path: ReactNode) => (
  <svg viewBox="0 0 16 16" className="size-3.5" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
    {path}
  </svg>
);

export const Icon = {
  plus: svg(<path d="M8 3v10M3 8h10" />),
  close: svg(<path d="m4 4 8 8M12 4l-8 8" />),
  chevron: svg(<path d="m6 4 4 4-4 4" />),
  more: svg(
    <>
      <circle cx="3.5" cy="8" r=".6" fill="currentColor" />
      <circle cx="8" cy="8" r=".6" fill="currentColor" />
      <circle cx="12.5" cy="8" r=".6" fill="currentColor" />
    </>,
  ),
  split: svg(
    <>
      <rect x="2" y="3" width="12" height="10" rx="1.5" />
      <path d="M8 3v10" />
    </>,
  ),
  branch: svg(
    <>
      <circle cx="4.5" cy="3.5" r="1.5" />
      <circle cx="4.5" cy="12.5" r="1.5" />
      <circle cx="11.5" cy="5.5" r="1.5" />
      <path d="M4.5 5v6M11.5 7c0 3-7 2-7 4" />
    </>,
  ),
  folder: svg(<path d="M2 4.5h4l1.5 1.5H14v6.5H2z" />),
};

/** A centered dialog. Closes on Escape or a click outside. */
export function Modal({ title, onClose, children }: { title: string; onClose: () => void; children: ReactNode }) {
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", onKey);
    box.current?.querySelector<HTMLElement>("input, button")?.focus();
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);
  return (
    <div
      className="fixed inset-0 z-50 flex items-start justify-center bg-black/40 pt-[15vh]"
      onMouseDown={(e) => e.target === e.currentTarget && onClose()}
    >
      <div ref={box} role="dialog" aria-label={title} className="w-full max-w-md rounded-lg border border-line bg-panel shadow-xl">
        <div className="border-b border-line px-4 py-3 font-medium">{title}</div>
        <div className="p-4">{children}</div>
      </div>
    </div>
  );
}

export function TextField({
  label,
  hint,
  ...rest
}: React.InputHTMLAttributes<HTMLInputElement> & { label: string; hint?: string }) {
  return (
    <label className="flex flex-col gap-1.5">
      <span className="text-[12px] font-medium">{label}</span>
      <input
        className="selectable h-8 rounded-md border border-line bg-bg px-2.5 outline-none focus:border-accent"
        {...rest}
      />
      {hint && <span className="text-[11px] text-muted">{hint}</span>}
    </label>
  );
}
