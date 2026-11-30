// Darstellung: System (Standard), Hell oder Dunkel. Gespeichert als `sebo.theme`.
// Erzwungen wird über `data-theme` auf <html>, das CSS setzt dann `color-scheme`.
import { loadPref, savePref } from "./library";

export const THEMES = ["system", "light", "dark"] as const;
export type Theme = (typeof THEMES)[number];

export const THEME_LABELS: Record<Theme, string> = {
  system: "System",
  light: "Hell",
  dark: "Dunkel",
};

// Statusleiste der installierten Web-App: Latte Mantle / Mocha Mantle wie in index.html.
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
  /** Nächster Modus: System → Hell → Dunkel → System. */
  cycle() {
    current = NEXT[current];
    savePref("theme", current);
    apply();
  },
  /** Beim Start vor dem ersten Zeichnen aufrufen. */
  init: apply,
};
