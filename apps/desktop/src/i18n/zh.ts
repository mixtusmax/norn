import type { MessageKey } from "./en";

export const zh: Record<MessageKey, string> = {
  "nav.home": "主页",
  "nav.settings": "设置",
  "sidebar.projects": "项目",
  "sidebar.projectsEmpty": "项目和 Agent 会话将在 M1 加入。",

  "conn.connecting": "正在连接守护进程…",
  "conn.connected": "已连接",
  "conn.disconnected": "已断开",
  "conn.retry": "{s} 秒后重试",

  "home.title": "Norn",
  "home.subtitle": "众多 Agent，织为一体。",
  "home.daemon": "守护进程",
  "home.version": "版本",
  "home.pid": "进程",
  "home.uptime": "运行时间",
  "home.clients": "客户端",
  "home.socket": "Socket",
  "home.data": "数据目录",
  "home.started": "由本窗口启动",
  "home.reused": "已在运行",
  "home.tryTitle": "试一试",
  "home.tryBody": "关闭这个窗口后，守护进程会继续运行。在终端里修改一项设置，这个窗口会立即同步：",
  "home.waiting": "正在等待守护进程，Norn 会自动启动它。",

  "settings.title": "设置",
  "settings.appearance": "外观",
  "settings.theme": "主题",
  "settings.theme.system": "跟随系统",
  "settings.theme.dark": "深色",
  "settings.theme.light": "浅色",
  "settings.language": "语言",
  "settings.language.auto": "自动",
  "settings.stored": "设置保存在守护进程中，所有 Norn 窗口和 norn 命令共用同一份设置。",
};
