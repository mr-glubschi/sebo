// Theme: system (default), light or dark. Stored as `sebo.theme`.
// Forced via `data-theme` on <html>, the CSS then sets `color-scheme`.
import { loadPref, savePref } from "./library";

export const THEMES = ["system", "light", "dark"] as const;
export type Theme = (typeof THEMES)[number];

export const THEME_LABELS: Record<Theme, string> = {
  system: "System",
  light: "Light",
  dark: "Dark",
};

// Status bar of the installed web app: Latte Mantle / Mocha Mantle as in index.html.
const BAR_COLORS = { light: "#e6e9ef", dark: "#181825" };

const NEXT: Record<Theme, Theme> = { system: "light", light: "dark", dark: "system" };

let current = $state<Theme>(loadPref("theme", THEMES, "system"));

function apply() {
  const root = document.documentElement;
  if (current === "system") delete root.dataset.theme;
  else root.dataset.theme = current;
  for (const meta of document.querySelectorAll<HTMLMetaElement>('meta[name="theme-color"]')) {
    const scheme = meta.media.includes("dark") ? "dark" : "light";
    meta.content = BAR_COLORS[current === "system" ? scheme : current];
  }
}

export const theme = {
  get value() {
    return current;
  },
  /** Next mode: system → light → dark → system. */
  cycle() {
    current = NEXT[current];
    savePref("theme", current);
    apply();
  },
  /** Call at startup before the first paint. */
  init: apply,
};
