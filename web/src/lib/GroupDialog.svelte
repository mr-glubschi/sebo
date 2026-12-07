<script lang="ts">
  import { api, errorText } from "./api";
  import type { GroupInfo } from "./bindings/GroupInfo";
  import Modal from "./Modal.svelte";
  import { toasts } from "./toast.svelte";
  import UsernameInput from "./UsernameInput.svelte";

  type Mode = { kind: "create" } | { kind: "rename"; group: GroupInfo } | { kind: "invite"; group: GroupInfo };

  interface Props {
    mode: Mode;
    onclose: () => void;
    /** After a change; for "create" with the new group. */
    onchanged: (group?: GroupInfo) => void;
  }

  let { mode, onclose, onchanged }: Props = $props();

  // Take the initial value from the props once.
  let value = $state((() => (mode.kind === "rename" ? mode.group.name : ""))());
  let busy = $state(false);
  let error = $state("");

  const title = $derived(
    mode.kind === "create"
      ? "New group"
      : mode.kind === "rename"
        ? "Rename group"
        : `Invite to “${mode.group.name}”`,
  );

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    if (busy) return;
    busy = true;
    error = "";
    try {
      if (mode.kind === "create") {
        const group = await api.createGroup(value.trim());
        toasts.show(`Group “${group.name}” created`);
        onchanged(group);
      } else if (mode.kind === "rename") {
        await api.renameGroup(mode.group.id, value.trim());
        onchanged();
      } else {
        await api.invite(mode.group.id, value);
        // Deliberately without feedback on whether the name exists.
        toasts.show(`Invitation sent to “${value}” if this account exists.`);
        onchanged();
      }
      onclose();
    } catch (e) {
      error = errorText(e);
      onchanged();
    } finally {
      busy = false;
    }
  }
</script>

<Modal {title} {onclose}>
  <form onsubmit={submit}>
    {#if mode.kind === "invite"}
      <UsernameInput bind:value autocomplete="off" autofocus />
      <p class="hint">Members: {mode.group.members.join(", ")}</p>
      <p class="hint">
        All members have equal rights: whoever accepts can change and delete everything in the group
        and invite more people. You can see in the member list whether the invitation was accepted.
      </p>
    {:else}
      <label>
        Name
        <!-- svelte-ignore a11y_autofocus -->
        <input type="text" bind:value maxlength="200" required autofocus />
      </label>
      {#if mode.kind === "create"}
        <p class="hint">
          A group is a shared space with its own folders and links. Afterwards you can invite
          others by their username.
        </p>
      {/if}
    {/if}
    {#if error}
      <p class="error" role="alert">{error}</p>
    {/if}
    <div class="actions">
      <button type="submit" disabled={busy}>
        {mode.kind === "create" ? "Create" : mode.kind === "rename" ? "Rename" : "Invite"}
      </button>
      <button type="button" class="secondary" onclick={onclose}>Cancel</button>
    </div>
  </form>
</Modal>

<style>
  form {
    display: grid;
    gap: 1rem;
  }

  form :global(label) {
    display: grid;
    gap: 0.35rem;
    font-size: 0.9rem;
  }

  p {
    margin: 0;
  }

  .hint {
    color: var(--muted);
    font-size: 0.85rem;
  }

  .error {
    color: var(--danger);
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
  }
</style>
