export const en = {
  "nav.home": "Home",
  "nav.settings": "Settings",
  "sidebar.projects": "Projects",
  "sidebar.projectsEmpty": "Projects and agent sessions arrive in M1.",

  "conn.connecting": "Connecting to daemon…",
  "conn.connected": "Connected",
  "conn.disconnected": "Disconnected",
  "conn.retry": "Retrying in {s}s",

  "home.title": "Norn",
  "home.subtitle": "Many agents, one weave.",
  "home.daemon": "Daemon",
  "home.version": "Version",
  "home.pid": "Process",
  "home.uptime": "Uptime",
  "home.clients": "Clients",
  "home.socket": "Socket",
  "home.data": "Data",
  "home.started": "Started by this window",
  "home.reused": "Already running",
  "home.tryTitle": "Try it",
  "home.tryBody": "The daemon keeps running when this window closes. Change a setting from a terminal and watch this window follow:",
  "home.waiting": "Waiting for the daemon. Norn starts it automatically.",

  "settings.title": "Settings",
  "settings.appearance": "Appearance",
  "settings.theme": "Theme",
  "settings.theme.system": "System",
  "settings.theme.dark": "Dark",
  "settings.theme.light": "Light",
  "settings.language": "Language",
  "settings.language.auto": "Automatic",
  "settings.stored": "Settings are stored by the daemon and shared with every Norn window and the norn command.",
} as const;

export type MessageKey = keyof typeof en;
