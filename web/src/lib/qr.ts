import type { QrMatrix } from "./bindings/QrMatrix";

/**
 * SVG-Pfad aus dem QR-Raster des Servers: ein Quadrat je dunklem Modul,
 * benachbarte Module einer Zeile zusammengefasst. Nur Zahlen, kein fremder Text.
 */
export function qrPath(qr: QrMatrix): string {
  const size = Math.floor(qr.size);
  if (!(size > 0) || qr.modules.length !== size * size) return "";
  const parts: string[] = [];
  for (let y = 0; y < size; y++) {
    let x = 0;
    while (x < size) {
      if (qr.modules[y * size + x] !== "1") {
        x++;
        continue;
      }
      const start = x;
      while (x < size && qr.modules[y * size + x] === "1") x++;
      parts.push(`M${start} ${y}h${x - start}v1h${start - x}z`);
    }
  }
  return parts.join("");
}
