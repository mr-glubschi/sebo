// Ablageziele beim Ziehen (Werte von `data-drop`), ohne Svelte, damit testbar.

/**
 * Ablageziel: Ordner-ID, eines der festen Ziele, eine Gruppe (ohne Ordner)
 * oder eine Stelle neben einem Ordner.
 */
export type DropTarget =
  | number
  | "unsorted"
  | "root"
  | "favorites"
  | { group: number }
  | { place: "before" | "after"; id: number };

export function parseTarget(value: string | null | undefined): DropTarget | undefined {
  if (value === undefined || value === null) return undefined;
  if (value === "none") return "unsorted";
  if (value === "root") return "root";
  if (value === "fav") return "favorites";
  const group = /^g:(\d{1,15})$/.exec(value);
  if (group) return { group: Number(group[1]) };
  const place = /^(before|after):(\d+)$/.exec(value);
  if (place) return { place: place[1] === "before" ? "before" : "after", id: Number(place[2]) };
  const id = Number(value);
  return Number.isInteger(id) && id > 0 ? id : undefined;
}
