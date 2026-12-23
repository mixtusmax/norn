import "@xterm/xterm/css/xterm.css";

import { FitAddon } from "@xterm/addon-fit";
import { Unicode11Addon } from "@xterm/addon-unicode11";
import { WebglAddon } from "@xterm/addon-webgl";
import { Terminal, type ITheme } from "@xterm/xterm";
import { useEffect, useRef } from "react";

import { errorMessage, terminalAttach, terminalDetach, terminalResize, terminalWrite } from "../lib/norn";
import { useStore } from "../lib/store";

const DARK: ITheme = {
  background: "#101216",
  foreground: "#d8dbe0",
  cursor: "#4fb3a9",
  cursorAccent: "#101216",
  selectionBackground: "#2b5e5a80",
  black: "#1b1f25",
  red: "#ef6a62",
  green: "#4cc38a",
  yellow: "#e0a84a",
  blue: "#6aa1f0",
  magenta: "#b18cf0",
  cyan: "#4fb3a9",
  white: "#c8ccd2",
  brightBlack: "#5c6470",
  brightRed: "#ff8a82",
  brightGreen: "#6fdca6",
  brightYellow: "#f2c26b",
  brightBlue: "#8db9ff",
  brightMagenta: "#c9a9ff",
  brightCyan: "#76d1c7",
  brightWhite: "#f1f3f5",
};

const LIGHT: ITheme = {
  background: "#fbfbfa",
  foreground: "#24272d",
  cursor: "#2b8a81",
  cursorAccent: "#fbfbfa",
  selectionBackground: "#2b8a8140",
  black: "#24272d",
  red: "#c2413b",
  green: "#2e8b57",
  yellow: "#a96f12",
  blue: "#2f6fd0",
  magenta: "#8a4fc9",
  cyan: "#1f7f78",
  white: "#d6d8dc",
  brightBlack: "#6a707a",
  brightRed: "#d9534c",
  brightGreen: "#38a169",
  brightYellow: "#c08420",
  brightBlue: "#4a86e8",
  brightMagenta: "#a26be0",
  brightCyan: "#2b9d94",
  brightWhite: "#f6f6f4",
};

const FONT = '"JetBrains Mono", "Fira Code", "Noto Sans Mono", "DejaVu Sans Mono", ui-monospace, monospace';

function currentTheme(): ITheme {
  return document.documentElement.dataset.theme === "light" ? LIGHT : DARK;
}

/**
 * One attached terminal. Mount it only while visible: on mount it attaches
 * (the daemon sends a snapshot of the screen), on unmount it detaches.
 * Remounted when `epoch` changes, i.e. after reconnecting to the daemon.
 */
export function TerminalView({ terminalId, focused }: { terminalId: number; focused: boolean }) {
  const host = useRef<HTMLDivElement>(null);
  const termRef = useRef<Terminal | null>(null);
  const epoch = useStore((s) => s.epoch);
  const themeSetting = useStore((s) => s.settings["ui.theme"]);

  useEffect(() => {
    const el = host.current;
    if (!el) return;
    const term = new Terminal({
      fontFamily: FONT,
      fontSize: 13,
      lineHeight: 1.15,
      cursorBlink: true,
      scrollback: 10_000,
      allowProposedApi: true,
      theme: currentTheme(),
      macOptionIsMeta: true,
    });
    termRef.current = term;
    const fit = new FitAddon();
    term.loadAddon(fit);
    term.loadAddon(new Unicode11Addon());
    term.unicode.activeVersion = "11";
    term.open(el);
    try {
      const webgl = new WebglAddon();
      webgl.onContextLoss(() => webgl.dispose());
      term.loadAddon(webgl);
    } catch {
      // No WebGL (e.g. a VM without 3D): the DOM renderer works fine.
    }

    // Ctrl+Shift+C / Ctrl+Shift+V copy and paste; plain Ctrl+C stays ^C.
    term.attachCustomKeyEventHandler((e) => {
      if (e.type !== "keydown" || !e.ctrlKey || !e.shiftKey) return true;
      if (e.code === "KeyC" && term.hasSelection()) {
        void navigator.clipboard.writeText(term.getSelection());
        return false;
      }
      if (e.code === "KeyV") {
        void navigator.clipboard.readText().then((text) => term.paste(text));
        return false;
      }
      return true;
    });

    let disposed = false;
    try {
      fit.fit();
    } catch {
      // Not laid out yet; the resize observer fits it later.
    }
    terminalAttach(terminalId, term.cols, term.rows, (bytes) => {
      if (!disposed) term.write(bytes);
    }).catch((err: unknown) => {
      if (!disposed) term.write(`\r\n\x1b[31m[${errorMessage(err)}]\x1b[0m\r\n`);
    });

    const input = term.onData((data) => {
      void terminalWrite(terminalId, data).catch(() => {});
    });

    let pending: number | undefined;
    let last = { cols: term.cols, rows: term.rows };
    const observer = new ResizeObserver(() => {
      window.clearTimeout(pending);
      pending = window.setTimeout(() => {
        if (disposed || el.clientWidth === 0 || el.clientHeight === 0) return;
        try {
          fit.fit();
        } catch {
          return;
        }
        if (term.cols !== last.cols || term.rows !== last.rows) {
          last = { cols: term.cols, rows: term.rows };
          void terminalResize(terminalId, term.cols, term.rows).catch(() => {});
        }
      }, 60);
    });
    observer.observe(el);

    return () => {
      disposed = true;
      window.clearTimeout(pending);
      observer.disconnect();
      input.dispose();
      void terminalDetach(terminalId).catch(() => {});
      term.dispose();
      termRef.current = null;
    };
  }, [terminalId, epoch]);

  // Follow theme changes (the attribute is set by App before this runs).
  useEffect(() => {
    const id = window.setTimeout(() => {
      if (termRef.current) termRef.current.options.theme = currentTheme();
    }, 0);
    return () => window.clearTimeout(id);
  }, [themeSetting]);

  useEffect(() => {
    if (focused) termRef.current?.focus();
  }, [focused, epoch, terminalId]);

  return <div ref={host} className="norn-terminal h-full w-full overflow-hidden px-2 pt-1.5" />;
}
