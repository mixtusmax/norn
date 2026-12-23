// Must be the first import of main.tsx: installs the dev mock (see mock.ts)
// before any module checks for the Tauri host. Removed from production builds.
import { installMock } from "./mock";

if (import.meta.env.DEV && new URLSearchParams(window.location.search).has("mock")) {
  installMock();
}
