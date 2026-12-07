// Fixed color palette for folder icons. The database only stores the key; the
// color values are in app.css as `--folder-<key>` (for light and dark each).
// The values are Catppuccin colors (Latte light, Mocha dark). In Mocha all have
// at least 3:1 contrast against the sidebar, in Latte the light tones (Peach,
// Yellow, Pink, Rosewater, Lavender, Green) do not reach that. No color: accent color.

export const FOLDER_COLORS: Record<string, string> = {
  red: "Red",
  orange: "Orange",
  yellow: "Yellow",
  green: "Green",
  teal: "Teal",
  blue: "Blue",
  indigo: "Indigo",
  purple: "Purple",
  pink: "Pink",
  brown: "Brown",
  gray: "Gray",
};

export const FOLDER_COLOR_NAMES = Object.keys(FOLDER_COLORS);

/** CSS color for a stored key; unknown or empty = accent color. */
export function folderColor(name: string | null | undefined): string {
  return name && Object.hasOwn(FOLDER_COLORS, name) ? `var(--folder-${name})` : "var(--accent)";
}
