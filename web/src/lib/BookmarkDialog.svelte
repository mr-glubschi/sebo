<script lang="ts">
  import { api, ApiError, errorText, type BookmarkChanges, type Place } from "./api";
  import type { Bookmark } from "./bindings/Bookmark";
  import { findUrls, normalizeUrl } from "./links";
  import FolderSelect from "./FolderSelect.svelte";
  import Icon from "./Icon.svelte";
  import {
    bookmarkPlace,
    folderPath,
    PERSONAL,
    placeName,
    samePlace,
    spacePlace,
    type Tree,
  } from "./library";
  import Modal from "./Modal.svelte";
  import { toasts } from "./toast.svelte";

  interface Props {
    tree: Tree;
    /** All bookmarks, to detect duplicate addresses. */
    bookmarks: Bookmark[];
    /** Prefill for new bookmarks (e.g. via “Share”). */
    initialUrl?: string;
    initialTitle?: string;
    /** Edit an existing bookmark; without: create a new one. */
    bookmark?: Bookmark;
    /** Preselection for new bookmarks. */
    place?: Place;
    /** New bookmarks become favorites right away (in the favorites view). */
    favorite?: boolean;
    onclose: () => void;
    /** After every change, so the list is reloaded. */
    onchanged: () => void;
  }

  let {
    tree,
    bookmarks,
    initialUrl,
    initialTitle,
    bookmark,
    place = PERSONAL,
    favorite: initialFavorite = false,
    onclose,
    onchanged,
  }: Props = $props();

  // Take the initial values from the props once.
  const initial = (() => ({
    url: bookmark?.url ?? initialUrl ?? "",
    title: bookmark?.title ?? initialTitle ?? "",
    folder: bookmark ? bookmarkPlace(bookmark) : place,
    favorite: bookmark ? bookmark.favorite : initialFavorite,
    editing: bookmark !== undefined,
  }))();

  let url = $state(initial.url);
  let title = $state(initial.title);
  let folder = $state<Place>(initial.folder);
  let favorite = $state(initial.favorite);
  let titleTouched = $state(initial.editing || initial.title !== "");
  let previewing = $state(false);
  let busy = $state(false);
  let error = $state("");
  let confirmDelete = $state(false);

  let previewFor = "";

  // The chosen folder or group is gone (e.g. in another tab): unsorted.
  $effect(() => {
    if (folder.folder_id !== null && !tree.byId.has(folder.folder_id)) {
      folder = spacePlace(folder.group_id);
    }
    if (folder.group_id !== null && !tree.groupById.has(folder.group_id)) folder = PERSONAL;
  });

  // Same address already saved? Only a hint, saving is still possible.
  const duplicate = $derived.by(() => {
    const raw = url.trim();
    if (raw === "") return undefined;
    const normalized = normalizeUrl(/^[a-z][a-z0-9+.-]*:/i.test(raw) ? raw : `https://${raw}`);
    if (!normalized) return undefined;
    return bookmarks.find((b) => b.url === normalized && b.id !== bookmark?.id);
  });

  const duplicatePlace = $derived(
    !duplicate
      ? ""
      : duplicate.folder_id === null
        ? placeName(tree, bookmarkPlace(duplicate), "Unsorted")
        : folderPath(tree, duplicate.folder_id)
            .map((f) => f.name)
            .join(" / "),
  );

  // Paste from the clipboard (only available over HTTPS or localhost).
  const canPaste = typeof navigator.clipboard?.readText === "function";

  async function paste() {
    try {
      const text = (await navigator.clipboard.readText()).trim();
      url = findUrls(text)[0] ?? text.slice(0, 2048);
      preview();
    } catch {
      error = "No access to the clipboard.";
    }
  }

  // Deliberately no automatic preview for prefilled addresses (sharing):
  // a foreign page could otherwise trigger fetches by the server via /share.
  // The title comes from the background fetch after saving.

  // Fetch a title suggestion once the URL has been entered.
  async function preview() {
    const value = url.trim();
    if (bookmark || titleTouched || value === "" || value === previewFor) return;
    previewFor = value;
    previewing = true;
    try {
      const result = await api.preview(value);
      if (!titleTouched && previewFor === value && result.title) title = result.title;
    } catch {
      // No suggestion, the title is fetched later in the background.
    } finally {
      if (previewFor === value) previewing = false;
    }
  }

  async function run(action: () => Promise<unknown>, close = true) {
    if (busy) return;
    busy = true;
    error = "";
    try {
      await action();
      onchanged();
      if (close) onclose();
    } catch (e) {
      error = errorText(e);
      // Deleted or changed in another tab: refresh the view.
      if (e instanceof ApiError && (e.status === 404 || e.status === 400)) onchanged();
      // The bookmark itself no longer exists: close the dialog.
      if (e instanceof ApiError && e.status === 404 && bookmark) {
        toasts.show("The bookmark has been deleted in the meantime.", true);
        onclose();
      }
    } finally {
      busy = false;
    }
  }

  function submit(event: SubmitEvent) {
    event.preventDefault();
    const trimmedTitle = title.trim();
    if (!bookmark) {
      run(async () => {
        const created = await api.createBookmark({
          url: url.trim(),
          title: trimmedTitle === "" ? undefined : trimmedTitle,
          place: folder,
        });
        if (favorite) await api.updateBookmark(created.id, { favorite: true });
      });
      return;
    }
    const changes: BookmarkChanges = {};
    if (url.trim() !== bookmark.url) changes.url = url.trim();
    if (trimmedTitle !== bookmark.title) changes.title = trimmedTitle;
    if (!samePlace(folder, bookmarkPlace(bookmark))) changes.place = folder;
    if (favorite !== bookmark.favorite) changes.favorite = favorite;
    if (Object.keys(changes).length === 0) {
      onclose();
      return;
    }
    const id = bookmark.id;
    run(() => api.updateBookmark(id, changes));
  }
</script>

<Modal title={bookmark ? "Edit bookmark" : "Add bookmark"} {onclose}>
  <form onsubmit={submit}>
    <div class="field">
      <label for="bookmark-url">Address</label>
      <div class="with-button">
        <!-- svelte-ignore a11y_autofocus -->
        <input
          id="bookmark-url"
          autofocus
          type="text"
          inputmode="url"
          autocomplete="off"
          autocapitalize="off"
          spellcheck="false"
          placeholder="https://…"
          maxlength="2048"
          bind:value={url}
          onblur={preview}
          onpaste={() => setTimeout(preview, 0)}
          required
        />
        {#if canPaste && !bookmark}
          <button
            type="button"
            class="secondary icon"
            aria-label="Paste from clipboard"
            title="Paste from clipboard"
            onclick={paste}
          >
            <Icon name="paste" />
          </button>
        {/if}
      </div>
      {#if duplicate}
        <p class="duplicate">Already saved in {duplicatePlace} as “{duplicate.title}”.</p>
      {/if}
    </div>

    <label>
      Title
      <input
        type="text"
        bind:value={title}
        oninput={() => (titleTouched = true)}
        placeholder={previewing ? "Loading title …" : "Leave empty: title of the page"}
        maxlength="300"
      />
    </label>

    <FolderSelect {tree} bind:value={folder} label="Folder" noneLabel="Unsorted" />

    <label class="checkbox">
      <input type="checkbox" bind:checked={favorite} />
      Favorite
    </label>

    {#if error}
      <p class="error" role="alert">{error}</p>
    {/if}

    <div class="actions">
      <button type="submit" disabled={busy}>{bookmark ? "Save" : "Add"}</button>
      <button type="button" class="secondary" onclick={onclose}>Cancel</button>
    </div>
  </form>

  {#if bookmark}
    {@const id = bookmark.id}
    <div class="more">
      <button
        type="button"
        class="secondary"
        disabled={busy}
        onclick={() => run(() => api.refreshBookmark(id))}
      >
        Reload title and images
      </button>
      {#if bookmark.image}
        <button
          type="button"
          class="secondary"
          disabled={busy}
          onclick={() => run(() => api.removeImage(id))}
        >
          Remove preview image
        </button>
      {/if}
      {#if confirmDelete}
        <!-- svelte-ignore a11y_autofocus -->
        <button
          type="button"
          class="danger"
          disabled={busy}
          autofocus
          onclick={() => run(() => api.deleteBookmark(id))}
        >
          Really delete
        </button>
      {:else}
        <button type="button" class="secondary danger-text" onclick={() => (confirmDelete = true)}>
          Delete
        </button>
      {/if}
    </div>
  {/if}
</Modal>

<style>
  form {
    display: grid;
    gap: 1rem;
  }

  .field {
    display: grid;
    gap: 0.35rem;
    font-size: 0.9rem;
  }

  .with-button {
    display: flex;
    gap: 0.5rem;
  }

  .with-button button {
    flex: none;
    border-color: var(--border);
  }

  .checkbox {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    font-size: 1rem;
  }

  .checkbox input {
    width: 1.15rem;
    height: 1.15rem;
    accent-color: var(--accent);
  }

  .duplicate {
    margin: 0;
    color: var(--muted);
    overflow-wrap: anywhere;
  }

  .actions,
  .more {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
  }

  .more {
    margin-top: 1.25rem;
    padding-top: 1rem;
    border-top: 1px solid var(--border);
  }
</style>
