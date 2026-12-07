// Multi-select: either bookmarks (main area) or folders (sidebar).

export type SelectionKind = "bookmark" | "folder";

class Selection {
  kind = $state<SelectionKind | null>(null);
  /** Replaced on every change so Svelte notices it. */
  ids = $state<ReadonlySet<number>>(new Set());
  /** Last clicked entry, starting point for shift-click. */
  anchor: number | null = null;

  get count() {
    return this.ids.size;
  }

  is(kind: SelectionKind) {
    return this.kind === kind;
  }

  start(kind: SelectionKind, id?: number) {
    this.kind = kind;
    this.ids = new Set(id === undefined ? [] : [id]);
    this.anchor = id ?? null;
  }

  toggle(id: number) {
    const next = new Set(this.ids);
    if (!next.delete(id)) next.add(id);
    this.ids = next;
    this.anchor = id;
  }

  add(ids: Iterable<number>) {
    this.ids = new Set([...this.ids, ...ids]);
  }

  set(ids: Iterable<number>) {
    this.ids = new Set(ids);
  }

  /** Remove entries that no longer exist (e.g. deleted in another tab). */
  keep(existing: (id: number) => boolean) {
    if ([...this.ids].every(existing)) return;
    this.ids = new Set([...this.ids].filter(existing));
  }

  clear() {
    this.kind = null;
    this.ids = new Set();
    this.anchor = null;
  }
}

export const selection = new Selection();
