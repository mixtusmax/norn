import { useEffect, useState } from "react";

import { HomeView } from "./components/HomeView";
import { SettingsView } from "./components/SettingsView";
import { Sidebar, type View } from "./components/Sidebar";
import { StatusBar } from "./components/StatusBar";
import { useLanguage } from "./i18n";
import { useStore } from "./lib/store";

/** Applies `ui.theme` (dark | light | system) to <html data-theme>. */
function useTheme() {
  const setting = useStore((s) => s.settings["ui.theme"]);
  useEffect(() => {
    const media = window.matchMedia("(prefers-color-scheme: dark)");
    const apply = () => {
      const theme = setting === "dark" || setting === "light" ? setting : media.matches ? "dark" : "light";
      document.documentElement.dataset.theme = theme;
    };
    apply();
    media.addEventListener("change", apply);
    return () => media.removeEventListener("change", apply);
  }, [setting]);
}

export function App() {
  const [view, setView] = useState<View>("home");
  const language = useLanguage();
  useTheme();
  useEffect(() => {
    document.documentElement.lang = language === "zh" ? "zh-CN" : "en";
  }, [language]);

  return (
    <div className="flex h-full flex-col">
      <div className="flex min-h-0 flex-1">
        <Sidebar view={view} onSelect={setView} />
        <main className="min-w-0 flex-1 overflow-y-auto">{view === "home" ? <HomeView /> : <SettingsView />}</main>
      </div>
      <StatusBar />
    </div>
  );
}
