import { useCallback } from "react";

import { useStore } from "../lib/store";
import { en, type MessageKey } from "./en";
import { zh } from "./zh";

export type Language = "en" | "zh";

const dictionaries: Record<Language, Record<MessageKey, string>> = { en, zh };

export const languageNames: Record<Language, string> = { en: "English", zh: "中文" };

function systemLanguage(): Language {
  return navigator.language.toLowerCase().startsWith("zh") ? "zh" : "en";
}

/** Resolved UI language from the `ui.language` setting (`auto` by default). */
export function useLanguage(): Language {
  const setting = useStore((s) => s.settings["ui.language"]);
  return setting === "en" || setting === "zh" ? setting : systemLanguage();
}

/** Translator: `t("conn.retry", { s: 3 })`. */
export function useT() {
  const lang = useLanguage();
  return useCallback(
    (key: MessageKey, vars?: Record<string, string | number>) => {
      let text = dictionaries[lang][key] ?? en[key];
      if (vars) for (const [k, v] of Object.entries(vars)) text = text.replace(`{${k}}`, String(v));
      return text;
    },
    [lang],
  );
}
