<script lang="ts">
  import { api, errorText } from "./api";
  import type { Folder } from "./bindings/Folder";
  import type { GroupInfo } from "./bindings/GroupInfo";
  import type { Invite } from "./bindings/Invite";
  import { drag } from "./drag.svelte";
  import Footer from "./Footer.svelte";
  import FolderTree from "./FolderTree.svelte";
  import Icon from "./Icon.svelte";
  import { folderPath, rootKey, routePath, type Route, type Tree } from "./library";
  import { selection } from "./selection.svelte";
  import { theme, THEME_LABELS } from "./theme.svelte";
  import { toasts } from "./toast.svelte";

  interface Props {
    tree: Tree;
    route: Route;
    counts: Map<number, number>;
    total: number;
    /** Bookmarks without a folder per space (keys like `rootKey`). */
    unsorted: Map<number | null, number>;
    favorites: number;
    invites: Invite[];
    username: string;
    onnavigate: (route: Route) => void;
    /** New folder in the personal space (`null`) or in a group. */
    onnewfolder: (groupId: number | null) => void;
    onfoldermenu: (folder: Folder, event: MouseEvent, trigger?: HTMLElement) => void;
    ongroupmenu: (group: GroupInfo, event: MouseEvent, trigger?: HTMLElement) => void;
    onnewgroup: () => void;
    oninvite: (invite: Invite, accept: boolean) => void;
    onaccount: () => void;
    /** Action for the selected folders. */
    onfolderbulk: (action: "merge" | "move" | "delete") => void;
    onlogout: () => void;
    /** After an import, so the list is reloaded. */
    onimported: () => void;
  }

  let {
    tree,
    route,
    counts,
    total,
    unsorted,
    favorites,
    invites,
    username,
    onnavigate,
    onnewfolder,
    onfoldermenu,
    ongroupmenu,
    onnewgroup,
    oninvite,
    onaccount,
    onfolderbulk,
    onlogout,
    onimported,
  }: Props = $props();

  let fileInput = $state<HTMLInputElement>();
  /** Same as on the server (`MAX_IMPORT_BYTES`). */
  const MAX_IMPORT_BYTES = 20 * 1024 * 1024;

  function count(n: number, one: string, many: string) {
    return `${n} ${n === 1 ? one : many}`;
  }

  // The current folder is inside a collapsed folder: expand its parents.
  $effect(() => {
    if (route.kind !== "folder") return;
    const ancestors = folderPath(tree, route.id).slice(0, -1);
    const closed = ancestors.filter((folder) => collapsed.has(folder.id));
    if (closed.length === 0) return;
    const next = new Set(collapsed);
    for (const folder of closed) next.delete(folder.id);
    collapsed = next;
  });
  let importing = $state(false);

  async function importFile(event: Event & { currentTarget: HTMLInputElement }) {
    const file = event.currentTarget.files?.[0];
    event.currentTarget.value = "";
    if (!file || importing) return;
    if (file.size > MAX_IMPORT_BYTES) {
      toasts.show("The file is too large (at most 20 MB).", true);
      return;
    }
    importing = true;
    try {
      const result = await api.importFile(file);
      const parts = [
        `Imported ${count(result.bookmarks, "bookmark", "bookmarks")} and ${count(result.folders, "folder", "folders")}`,
      ];
      if (result.duplicates > 0) parts.push(`${result.duplicates} already present`);
      if (result.invalid > 0) parts.push(`${result.invalid} invalid`);
      if (result.dropped > 0) parts.push(`${result.dropped} left out because of the limit`);
      toasts.show(parts.join(", "));
      onimported();
    } catch (e) {
      toasts.show(errorText(e), true);
    } finally {
      importing = false;
    }
  }

  const COLLAPSED_KEY = "sebo.collapsed";

  function loadCollapsed(): Set<number> {
    try {
      const stored = JSON.parse(localStorage.getItem(COLLAPSED_KEY) ?? "[]");
      return new Set(Array.isArray(stored) ? stored.filter(Number.isInteger) : []);
    } catch {
      return new Set();
    }
  }

  let collapsed = $state(loadCollapsed());

  function toggle(id: number) {
    const next = new Set(collapsed);
    if (!next.delete(id)) next.add(id);
    collapsed = next;
    try {
      localStorage.setItem(COLLAPSED_KEY, JSON.stringify([...next]));
    } catch {
      // no storage, then not
    }
  }

  // Plain clicks stay within the app, Ctrl/middle click still opens a new tab.
  function navigate(target: Route, event: MouseEvent) {
    if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) {
      return;
    }
    event.preventDefault();
    onnavigate(target);
  }

  const selecting = $derived(selection.is("folder"));
  // A dragged subfolder or group folder can be dropped on the heading
  // “Folders”: personal top level.
  const rootDrop = $derived.by(() => {
    if (drag.item?.kind !== "folder") return false;
    const folder = tree.byId.get(drag.item.id);
    return folder !== undefined && (folder.parent_id !== null || folder.group_id !== null);
  });
  const draggingFolder = $derived(drag.item?.kind === "folder");

  const FAVORITES: Route = { kind: "favorites" };
  const ALL: Route = { kind: "all" };
  const UNSORTED: Route = { kind: "unsorted" };
</script>

<nav aria-label="Folders">
  <div class="brand"><img src="/icon.svg" alt="" width="28" height="28" />SEBO</div>

  <ul class="fixed">
    <li>
      <a
        href={routePath(FAVORITES)}
        class:active={route.kind === "favorites"}
        class:drop-over={drag.target === "fav" && drag.item?.kind === "bookmark"}
        data-drop="fav"
        onclick={(event) => navigate(FAVORITES, event)}
      >
        <Icon name="star" />
        <span class="name">Favorites</span>
        <span class="count">{favorites}</span>
      </a>
    </li>
    <li>
      <a
        href={routePath(ALL)}
        class:active={route.kind === "all"}
        onclick={(event) => navigate(ALL, event)}
      >
        <Icon name="all" />
        <span class="name">All bookmarks</span>
        <span class="count">{total}</span>
      </a>
    </li>
    <li>
      <a
        href={routePath(UNSORTED)}
        class:active={route.kind === "unsorted"}
        class:drop-over={drag.target === "none"}
        data-drop="none"
        onclick={(event) => navigate(UNSORTED, event)}
      >
        <Icon name="inbox" />
        <span class="name">Unsorted</span>
        <span class="count">{unsorted.get(null) ?? 0}</span>
      </a>
    </li>
  </ul>

  {#if rootDrop}
    <div class="section root-drop" class:drop-over={drag.target === "root"} data-drop="root">
      <Icon name="move" />
      <span>Drop here: top level</span>
    </div>
  {:else if selecting}
    <div class="section selectbar" role="toolbar" aria-label="Selected folders">
      <span class="selected-count">{selection.count} selected</span>
      <button
        type="button"
        class="icon"
        aria-label="Merge"
        title="Merge"
        disabled={selection.count < 2}
        onclick={() => onfolderbulk("merge")}
      >
        <Icon name="merge" />
      </button>
      <button
        type="button"
        class="icon"
        aria-label="Move"
        title="Move"
        disabled={selection.count === 0}
        onclick={() => onfolderbulk("move")}
      >
        <Icon name="move" />
      </button>
      <button
        type="button"
        class="icon danger-text"
        aria-label="Delete"
        title="Delete"
        disabled={selection.count === 0}
        onclick={() => onfolderbulk("delete")}
      >
        <Icon name="trash" />
      </button>
      <button
        type="button"
        class="icon"
        aria-label="End selection"
        title="End selection"
        onclick={() => selection.clear()}
      >
        <Icon name="close" />
      </button>
    </div>
  {:else}
    <div class="section">
      <span>Folders</span>
      <button type="button" class="icon" aria-label="New folder" onclick={() => onnewfolder(null)}>
        <Icon name="folderPlus" />
      </button>
    </div>
  {/if}

  {#if (tree.children.get(null)?.length ?? 0) === 0}
    <p class="empty">No folders yet.</p>
  {:else}
    <FolderTree
      {tree}
      parent={null}
      depth={0}
      {route}
      {counts}
      {collapsed}
      ontoggle={toggle}
      onnavigate={navigate}
      onmenu={onfoldermenu}
      {selecting}
      selected={selection.ids}
      onselect={(id) => selection.toggle(id)}
    />
  {/if}

  {#if invites.length > 0}
    <div class="section"><span>Invitations</span></div>
    <ul class="invites">
      {#each invites as invite (invite.group_id)}
        <li>
          <p>
            {#if invite.invited_by}<strong>{invite.invited_by}</strong> invites you to{:else}Invitation to{/if}
            “{invite.group_name}”.
          </p>
          <div class="invite-actions">
            <button type="button" onclick={() => oninvite(invite, true)}>Accept</button>
            <button type="button" class="secondary" onclick={() => oninvite(invite, false)}>
              Decline
            </button>
          </div>
        </li>
      {/each}
    </ul>
  {/if}

  {#each tree.groups as group (group.id)}
    {@const target: Route = { kind: "group", id: group.id }}
    {@const drop = `g:${group.id}`}
    {@const folders = tree.children.get(rootKey(group.id)) ?? []}
    <!-- Drag folders onto the heading: top level of the group. -->
    <div
      class="section group-head"
      class:drop-over={draggingFolder && drag.target === drop}
      data-drop={drop}
      title={group.members.join(", ")}
    >
      <span class="group-name">{group.name}</span>
      <span class="group-buttons">
        <button
          type="button"
          class="icon"
          aria-label="New folder in {group.name}"
          onclick={() => onnewfolder(group.id)}
        >
          <Icon name="folderPlus" />
        </button>
        <button
          type="button"
          class="icon"
          aria-label="Actions for group {group.name}"
          aria-haspopup="menu"
          onclick={(event) => ongroupmenu(group, event, event.currentTarget)}
        >
          <Icon name="more" />
        </button>
      </span>
    </div>
    <ul class="fixed">
      <li>
        <a
          href={routePath(target)}
          class:active={route.kind === "group" && route.id === group.id}
          class:drop-over={drag.target === drop && !draggingFolder}
          data-drop={drop}
          onclick={(event) => navigate(target, event)}
          oncontextmenu={(event) => ongroupmenu(group, event)}
        >
          <Icon name="inbox" />
          <span class="name">Unsorted</span>
          <span class="count">{unsorted.get(rootKey(group.id)) ?? 0}</span>
        </a>
      </li>
    </ul>
    {#if folders.length > 0}
      <FolderTree
        {tree}
        parent={rootKey(group.id)}
        depth={0}
        {route}
        {counts}
        {collapsed}
        ontoggle={toggle}
        onnavigate={navigate}
        onmenu={onfoldermenu}
        {selecting}
        selected={selection.ids}
        onselect={(id) => selection.toggle(id)}
      />
    {/if}
  {/each}

  <button type="button" class="new-group" onclick={onnewgroup}>
    <Icon name="users" />
    New group
  </button>

  <div class="bottom">
    <div class="transfer">
      <button
        type="button"
        class="secondary"
        disabled={importing}
        onclick={() => fileInput?.click()}
        title="HTML export file from a browser or from SEBO"
      >
        {importing ? "Importing …" : "Import"}
      </button>
      <a class="button secondary" href="/api/export" download>Export</a>
      <button
        type="button"
        class="secondary theme"
        onclick={() => theme.cycle()}
        title="Appearance: {THEME_LABELS[theme.value]} (click to change)"
        aria-label="Appearance: {THEME_LABELS[theme.value]}"
      >
        <Icon name={theme.value === "light" ? "sun" : theme.value === "dark" ? "moon" : "monitor"} />
      </button>
      <input
        bind:this={fileInput}
        type="file"
        accept=".html,.htm,text/html"
        hidden
        onchange={importFile}
      />
    </div>
    <div class="account">
      <button
        type="button"
        class="secondary"
        onclick={onaccount}
        aria-label="Account: {username}"
        title="Manage account"
      >
        <Icon name="user" />
        <span class="username">{username}</span>
      </button>
      <button
        type="button"
        class="secondary icon-only"
        onclick={onlogout}
        aria-label="Sign out"
        title="Sign out"
      >
        <Icon name="logout" />
      </button>
    </div>
    <Footer />
  </div>
</nav>

<style>
  nav {
    display: flex;
    flex-direction: column;
    min-height: 100%;
    padding: 0.75rem 0.75rem 0;
  }

  .brand {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    padding: 0.25rem 0.5rem 0.75rem;
    color: var(--accent);
    font-size: 1.2rem;
    font-weight: 700;
  }

  .brand img {
    flex: none;
    width: 1.75rem;
    height: 1.75rem;
  }

  .fixed {
    list-style: none;
    margin: 0;
    padding: 0;
  }

  .fixed a {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    padding: 0.45rem 0.5rem;
    color: inherit;
    text-decoration: none;
    border-radius: calc(var(--radius) - 4px);
  }

  .fixed a:hover {
    background: var(--hover);
  }

  .fixed a.active {
    background: var(--selected);
  }

  .name {
    flex: 1;
  }

  .count {
    color: var(--muted);
    font-size: 0.8rem;
  }

  .section {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin: 1rem 0 0.25rem;
    padding-left: 0.5rem;
    color: var(--muted);
    font-size: 0.8rem;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.05em;
  }

  .section button {
    color: var(--muted);
  }

  /* Same height as the heading, so nothing jumps while dragging. */
  .root-drop {
    justify-content: flex-start;
    gap: 0.5rem;
    min-height: 2.15rem;
    margin-inline: 0;
    padding-inline: 0.5rem;
    color: var(--accent);
    text-transform: none;
    letter-spacing: 0;
    border: 2px dashed currentColor;
    border-radius: calc(var(--radius) - 4px);
  }

  .selectbar {
    gap: 0.1rem;
    color: var(--text);
    text-transform: none;
    letter-spacing: 0;
  }

  .selected-count {
    flex: 1;
  }

  .selectbar button.danger-text {
    color: var(--danger);
  }

  .empty {
    margin: 0.25rem 0.5rem;
    color: var(--muted);
    font-size: 0.9rem;
  }

  .bottom {
    margin-top: auto;
    padding-top: 1.5rem;
  }

  .transfer {
    display: grid;
    grid-template-columns: 1fr 1fr auto;
    gap: 0.5rem;
    margin-bottom: 0.5rem;
  }

  .transfer > * {
    font-size: 0.9rem;
    font-weight: 500;
    padding-inline: 0.5rem;
  }

  .theme {
    display: grid;
    place-items: center;
  }

  .account {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    gap: 0.5rem;
  }

  .account button {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    min-width: 0;
    font-weight: 500;
  }

  .account .icon-only {
    padding-inline: 0.6rem;
  }

  .username {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .group-head {
    gap: 0.25rem;
    border-radius: calc(var(--radius) - 4px);
  }

  .group-name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .group-buttons {
    display: flex;
    flex: none;
  }

  .new-group {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    margin-top: 1rem;
    padding: 0.45rem 0.5rem;
    color: var(--muted);
    font-size: 0.9rem;
    font-weight: 500;
    background: none;
    border: none;
    border-radius: calc(var(--radius) - 4px);
  }

  .new-group:hover {
    background: var(--hover);
    color: var(--text);
  }

  .invites {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    gap: 0.5rem;
  }

  .invites li {
    padding: 0.6rem 0.6rem 0.6rem 0.75rem;
    border-left: 3px solid var(--accent);
    background: var(--bg);
    border-radius: 0 calc(var(--radius) - 4px) calc(var(--radius) - 4px) 0;
    font-size: 0.9rem;
  }

  .invites p {
    margin: 0 0 0.5rem;
    overflow-wrap: anywhere;
  }

  .invite-actions {
    display: flex;
    flex-wrap: wrap;
    gap: 0.4rem;
  }

  .invite-actions button {
    padding: 0.3rem 0.7rem;
    font-size: 0.85rem;
  }

  .bottom :global(footer) {
    padding: 1rem 0 calc(1rem + env(safe-area-inset-bottom));
  }
</style>
