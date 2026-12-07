import { parseTarget, type DropTarget } from "./dropTarget";
import { findUrls, normalizeUrl } from "./links";

export { parseTarget, type DropTarget } from "./dropTarget";

// Moving bookmarks and folders by dragging, for mouse and touch.
//
// Mouse: dragging starts after a few pixels of movement.
// Touch: dragging starts after a long press; a short swipe scrolls normally.
// Drop targets are elements with `data-drop`: folder ID, "none" (unsorted),
// "root" (top level, folders only), "g:<id>" (group: unsorted or top
// level) or "fav" (favorites, bookmarks only).
// Folder rows with `data-reorder` are split in three while dragging a folder: top
// edge = before, bottom edge = after, middle = into. With `data-reorder="top"`
// (expanded folder, its subfolders follow below) there is no "after".

export type DragItem =
  | { kind: "bookmark"; id: number; label: string }
  | { kind: "folder"; id: number; label: string; icon: string | null; color: string | null };

/** Share of the row height at the top and bottom that means "before" or "after". */
const REORDER_EDGE = 0.3;

const LONG_PRESS_MS = 450;
const MOUSE_THRESHOLD = 6;
const TOUCH_TOLERANCE = 10;

class DragState {
  /** Element currently being dragged. */
  item = $state<DragItem | null>(null);
  x = $state(0);
  y = $state(0);
  /** Value of `data-drop` under the pointer (also when dragging links from outside). */
  target = $state<string | null>(null);

  /** Called on drop (set by the page). */
  ondrop: ((item: DragItem, target: DropTarget) => void) | null = null;
  /** Called at the start, e.g. to open the menu on phones. */
  onstart: ((item: DragItem) => void) | null = null;
}

export const drag = new DragState();

export function targetAt(x: number, y: number): string | null {
  const element = document.elementFromPoint(x, y);
  const target = element?.closest<HTMLElement>("[data-drop]");
  const value = target?.dataset.drop ?? null;
  const reorder = target?.dataset.reorder;
  if (value && reorder && drag.item?.kind === "folder") {
    const box = target.getBoundingClientRect();
    const at = (y - box.top) / box.height;
    if (at < REORDER_EDGE) return `before:${value}`;
    if (at > 1 - REORDER_EDGE && reorder !== "top") return `after:${value}`;
  }
  return value;
}

/** Svelte action: makes an element draggable. */
export function draggable(node: HTMLElement, initial: DragItem) {
  let item = initial;
  let pointerId: number | null = null;
  let pointerType = "";
  let startX = 0;
  let startY = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;
  /** Cancelled with Escape; the finger or mouse button is still down. */
  let cancelled = false;

  function down(event: PointerEvent) {
    if (event.button !== 0 || drag.item || pointerId !== null) return;
    if ((event.target as Element).closest("button, input, select, textarea")) return;
    pointerId = event.pointerId;
    pointerType = event.pointerType;
    startX = event.clientX;
    startY = event.clientY;
    if (pointerType !== "mouse") timer = setTimeout(() => begin(startX, startY), LONG_PRESS_MS);
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
    window.addEventListener("pointercancel", cancel);
  }

  function begin(x: number, y: number) {
    clearTimeout(timer);
    drag.item = item;
    drag.x = x;
    drag.y = y;
    drag.target = null;
    document.documentElement.classList.add("dragging");
    if (pointerType !== "mouse") navigator.vibrate?.(15);
    window.addEventListener("keydown", keydown, true);
    drag.onstart?.(item);
  }

  function keydown(event: KeyboardEvent) {
    if (event.key !== "Escape" || !drag.item) return;
    event.preventDefault();
    event.stopPropagation();
    finish();
    cancelled = true;
  }

  function move(event: PointerEvent) {
    if (event.pointerId !== pointerId || cancelled) return;
    if (drag.item) {
      drag.x = event.clientX;
      drag.y = event.clientY;
      drag.target = targetAt(event.clientX, event.clientY);
      return;
    }
    const distance = Math.hypot(event.clientX - startX, event.clientY - startY);
    if (pointerType === "mouse") {
      if (distance > MOUSE_THRESHOLD) begin(event.clientX, event.clientY);
    } else if (distance > TOUCH_TOLERANCE) {
      // The finger moves before the wait is over: normal scrolling.
      cleanup();
    }
  }

  function up(event: PointerEvent) {
    if (event.pointerId !== pointerId) return;
    if (cancelled) {
      suppressClick();
    } else if (drag.item) {
      const target = parseTarget(targetAt(event.clientX, event.clientY));
      const dragged = drag.item;
      finish();
      suppressClick();
      if (target !== undefined) drag.ondrop?.(dragged, target);
    }
    cleanup();
  }

  function cancel(event: PointerEvent) {
    if (event.pointerId !== pointerId) return;
    if (drag.item) finish();
    cleanup();
  }

  function finish() {
    drag.item = null;
    drag.target = null;
    document.documentElement.classList.remove("dragging");
  }

  function cleanup() {
    clearTimeout(timer);
    pointerId = null;
    cancelled = false;
    window.removeEventListener("keydown", keydown, true);
    window.removeEventListener("pointermove", move);
    window.removeEventListener("pointerup", up);
    window.removeEventListener("pointercancel", cancel);
  }

  // Do not scroll while dragging (must already be registered on touch).
  function touchmove(event: TouchEvent) {
    if (drag.item && pointerId !== null) event.preventDefault();
  }

  // Otherwise a long press opens the context menu of the link.
  function contextmenu(event: Event) {
    if (pointerId !== null && pointerType !== "mouse") event.preventDefault();
  }

  node.addEventListener("pointerdown", down);
  node.addEventListener("touchmove", touchmove, { passive: false });
  node.addEventListener("contextmenu", contextmenu);
  node.addEventListener("dragstart", preventNativeDrag);

  return {
    update(next: DragItem) {
      item = next;
    },
    destroy() {
      if (pointerId !== null && drag.item) finish();
      cleanup();
      node.removeEventListener("pointerdown", down);
      node.removeEventListener("touchmove", touchmove);
      node.removeEventListener("contextmenu", contextmenu);
      node.removeEventListener("dragstart", preventNativeDrag);
    },
  };
}

// Native dragging of links and images would collide with our own dragging.
function preventNativeDrag(event: DragEvent) {
  event.preventDefault();
}

/** The click after releasing should not open the link. */
function suppressClick() {
  const block = (event: MouseEvent) => {
    event.preventDefault();
    event.stopPropagation();
  };
  window.addEventListener("click", block, { capture: true, once: true });
  setTimeout(() => window.removeEventListener("click", block, { capture: true }), 400);
}

export interface DroppedLink {
  url: string;
  title?: string;
}

const MAX_DROPPED = 100;

/** Does the drag from outside contain a link or text? */
export function hasLink(data: DataTransfer | null): boolean {
  if (!data) return false;
  const types = Array.from(data.types);
  return ["text/uri-list", "text/plain", "text/x-moz-url", "text/html"].some((type) =>
    types.includes(type),
  );
}

/** Read links from a drop from outside (browser tab, bookmark, text). */
export function droppedLinks(data: DataTransfer): DroppedLink[] {
  const links: DroppedLink[] = [];

  // Firefox: alternating URL and title
  const moz = data.getData("text/x-moz-url");
  if (moz) {
    const lines = moz.split(/\r?\n/);
    for (let i = 0; i < lines.length; i += 2) {
      const url = lines[i];
      if (url) links.push({ url, title: lines[i + 1] });
    }
  }

  if (links.length === 0) {
    const uris = data
      .getData("text/uri-list")
      .split(/\r?\n/)
      .map((line) => line.trim())
      .filter((line) => line !== "" && !line.startsWith("#"));
    const title = uris.length === 1 ? titleFromHtml(data.getData("text/html")) : undefined;
    for (const url of uris) links.push({ url, title });
  }

  if (links.length === 0) {
    const html = data.getData("text/html");
    if (html) {
      const doc = new DOMParser().parseFromString(html, "text/html");
      for (const anchor of Array.from(doc.querySelectorAll("a[href]")).slice(0, MAX_DROPPED)) {
        const href = anchor.getAttribute("href") ?? "";
        const text = anchor.textContent?.replace(/\s+/g, " ").trim();
        links.push({ url: href, title: text ? text.slice(0, 300) : undefined });
      }
    }
  }

  if (links.length === 0) {
    const text = data.getData("text/plain");
    for (const url of findUrls(text)) links.push({ url });
  }

  const seen = new Set<string>();
  const result: DroppedLink[] = [];
  for (const link of links) {
    const url = normalizeUrl(link.url);
    if (!url || seen.has(url)) continue;
    seen.add(url);
    const title = link.title?.trim();
    result.push({ url, title: title && title !== link.url.trim() ? title : undefined });
    if (result.length >= MAX_DROPPED) break;
  }
  return result;
}

// Text of the first link. DOMParser runs nothing; the result is only used as text.
function titleFromHtml(html: string): string | undefined {
  if (!html) return undefined;
  const doc = new DOMParser().parseFromString(html, "text/html");
  const text = doc.querySelector("a")?.textContent?.replace(/\s+/g, " ").trim();
  return text ? text.slice(0, 300) : undefined;
}
