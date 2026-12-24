import { isPermissionGranted, requestPermission, sendNotification } from "@tauri-apps/plugin-notification";
import { useEffect, useState } from "react";

import { HomeView } from "./components/HomeView";
import { ProvidersView, type ProvidersTab } from "./components/ProvidersView";
import { SettingsView } from "./components/SettingsView";
import { Sidebar, type View } from "./components/Sidebar";
import { StatusBar } from "./components/StatusBar";
import { WorkspaceView } from "./components/WorkspaceView";
import { useLanguage } from "./i18n";
import { getState, onNotice, useStore } from "./lib/store";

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

/** True if the user is looking at this session right now. */
function isOnScreen(sessionId: string, view: View): boolean {
  if (!document.hasFocus() || document.visibilityState !== "visible" || view !== "workspace") return false;
  const { selected, layouts, sessions } = getState();
  const s = sessions[sessionId];
  if (!s || s.workspaceId !== selected) return false;
  const layout = layouts[s.workspaceId];
  return layout?.active === sessionId || layout?.split === sessionId || layout === undefined;
}

/** Desktop notifications for agents that need the user, unless already visible. */
function useNotifications(view: View) {
  useEffect(() => {
    let allowed = false;
    void (async () => {
      allowed = await isPermissionGranted();
      if (!allowed) allowed = (await requestPermission()) === "granted";
    })();
    return onNotice((n) => {
      if (allowed && !isOnScreen(n.sessionId, view)) sendNotification({ title: n.title, body: n.body });
    });
  }, [view]);
}

export function App() {
  const selected = useStore((s) => s.selected);
  const workspace = useStore((s) => (s.selected ? s.workspaces[s.selected] : undefined));
  const [view, setView] = useState<View>(selected ? "workspace" : "home");
  const [providersTab, setProvidersTab] = useState<ProvidersTab>("profiles");
  const language = useLanguage();
  useTheme();
  useNotifications(view);
  useEffect(() => {
    document.documentElement.lang = language === "zh" ? "zh-CN" : "en";
  }, [language]);

  const shown: View = view === "workspace" && !workspace ? "home" : view;
  const openProviders = (tab: ProvidersTab) => {
    setProvidersTab(tab);
    setView("providers");
  };

  return (
    <div className="flex h-full flex-col">
      <div className="flex min-h-0 flex-1">
        <Sidebar view={shown} onNavigate={setView} />
        <main className="min-w-0 flex-1 overflow-hidden">
          {shown === "workspace" && workspace ? (
            <WorkspaceView key={workspace.id} workspace={workspace} />
          ) : (
            <div className="h-full overflow-y-auto">
              {shown === "providers" ? (
                <ProvidersView initialTab={providersTab} />
              ) : shown === "settings" ? (
                <SettingsView />
              ) : (
                <HomeView />
              )}
            </div>
          )}
        </main>
      </div>
      <StatusBar onOpenProviders={openProviders} />
    </div>
  );
}
