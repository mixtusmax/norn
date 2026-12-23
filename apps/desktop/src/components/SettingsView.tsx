import { languageNames, useT } from "../i18n";
import type { MessageKey } from "../i18n/en";
import { setSetting, useStore } from "../lib/store";

interface Option {
  value: string;
  label: string;
}

function Segmented({ value, options, onChange, label }: { value: string; options: Option[]; onChange: (v: string) => void; label: string }) {
  return (
    <div role="radiogroup" aria-label={label} className="inline-flex rounded-md border border-line bg-raised p-0.5">
      {options.map((o) => {
        const active = o.value === value;
        return (
          <button
            key={o.value}
            type="button"
            role="radio"
            aria-checked={active}
            onClick={() => onChange(o.value)}
            className={`h-7 rounded px-3 transition-colors ${active ? "bg-panel text-fg shadow-sm" : "text-muted hover:text-fg"}`}
          >
            {o.label}
          </button>
        );
      })}
    </div>
  );
}

function Field({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <div className="flex items-center justify-between gap-6 px-4 py-3">
      <span>{label}</span>
      {children}
    </div>
  );
}

export function SettingsView() {
  const t = useT();
  const theme = useStore((s) => s.settings["ui.theme"]);
  const language = useStore((s) => s.settings["ui.language"]);
  const connected = useStore((s) => s.connection.state === "connected");

  const themes: Option[] = (["system", "dark", "light"] as const).map((v) => ({
    value: v,
    label: t(`settings.theme.${v}` as MessageKey),
  }));
  const languages: Option[] = [
    { value: "auto", label: t("settings.language.auto") },
    { value: "zh", label: languageNames.zh },
    { value: "en", label: languageNames.en },
  ];

  return (
    <div className="mx-auto flex w-full max-w-2xl flex-col gap-6 px-8 py-12">
      <h1 className="text-xl font-semibold tracking-tight">{t("settings.title")}</h1>

      <section>
        <h2 className="mb-2 text-[11px] font-medium text-muted">{t("settings.appearance")}</h2>
        <fieldset disabled={!connected} className="divide-y divide-line rounded-lg border border-line bg-panel disabled:opacity-60">
          <Field label={t("settings.theme")}>
            <Segmented
              label={t("settings.theme")}
              value={typeof theme === "string" ? theme : "system"}
              options={themes}
              onChange={(v) => void setSetting("ui.theme", v === "system" ? null : v)}
            />
          </Field>
          <Field label={t("settings.language")}>
            <Segmented
              label={t("settings.language")}
              value={typeof language === "string" ? language : "auto"}
              options={languages}
              onChange={(v) => void setSetting("ui.language", v === "auto" ? null : v)}
            />
          </Field>
        </fieldset>
        <p className="mt-2 text-[12px] text-muted">{t("settings.stored")}</p>
      </section>
    </div>
  );
}
