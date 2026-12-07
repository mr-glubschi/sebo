<script lang="ts">
  import { api, errorText, type Confirmation } from "./api";
  import type { GroupInfo } from "./bindings/GroupInfo";
  import type { TotpSetup } from "./bindings/TotpSetup";
  import Modal from "./Modal.svelte";
  import RecoveryCodes from "./RecoveryCodes.svelte";
  import { toasts } from "./toast.svelte";
  import TotpSecret from "./TotpSecret.svelte";
  import UsernameInput from "./UsernameInput.svelte";

  interface Props {
    username: string;
    groups: GroupInfo[];
    onclose: () => void;
    onrenamed: (username: string) => void;
    /** Account deleted: back to sign-in. */
    ondeleted: () => void;
  }

  let { username, groups, onclose, onrenamed, ondeleted }: Props = $props();

  type Step =
    | { kind: "menu" }
    | { kind: "username" }
    | { kind: "password" }
    | { kind: "totp" }
    | { kind: "totpConfirm"; setup: TotpSetup }
    | { kind: "totpCodes"; codes: string[] }
    | { kind: "delete" };

  let step = $state<Step>({ kind: "menu" });
  let newUsername = $state("");
  let newPassword = $state("");
  let repeat = $state("");
  let password = $state("");
  let code = $state("");
  let newCode = $state("");
  let error = $state("");
  let busy = $state(false);

  const MIN_PASSWORD = 12;

  /** Groups in which the user is the last member. */
  const lastMemberOf = $derived(groups.filter((group) => group.members.length <= 1));

  function go(next: Step) {
    step = next;
    error = "";
    password = "";
    code = "";
    newCode = "";
    newPassword = "";
    repeat = "";
    newUsername = next.kind === "username" ? username : "";
  }

  function confirmation(): Confirmation {
    return { password, code };
  }

  async function run(action: () => Promise<void>) {
    if (busy) return;
    busy = true;
    error = "";
    try {
      await action();
    } catch (e) {
      error = errorText(e);
      code = "";
      newCode = "";
    } finally {
      busy = false;
    }
  }

  function changeUsername(event: SubmitEvent) {
    event.preventDefault();
    run(async () => {
      const info = await api.changeUsername(newUsername, confirmation());
      toasts.show(`Username changed to “${info.username}”`);
      onrenamed(info.username);
      onclose();
    });
  }

  function changePassword(event: SubmitEvent) {
    event.preventDefault();
    if (newPassword !== repeat) {
      error = "The new passwords do not match.";
      return;
    }
    run(async () => {
      await api.changePassword(newPassword, confirmation());
      toasts.show("Password changed. Other devices have been signed out.");
      onclose();
    });
  }

  function startTotp(event: SubmitEvent) {
    event.preventDefault();
    run(async () => {
      const setup = await api.startTotp(confirmation());
      go({ kind: "totpConfirm", setup });
    });
  }

  function confirmTotp(event: SubmitEvent) {
    event.preventDefault();
    run(async () => {
      const result = await api.confirmTotp(newCode);
      go({ kind: "totpCodes", codes: result.recovery_codes });
    });
  }

  function deleteAccount(event: SubmitEvent) {
    event.preventDefault();
    run(async () => {
      await api.deleteAccount(confirmation());
      ondeleted();
    });
  }

  const TITLES: Record<Step["kind"], string> = {
    menu: "Account",
    username: "Change username",
    password: "Change password",
    totp: "Set up two-factor again",
    totpConfirm: "Set up two-factor again",
    totpCodes: "New recovery codes",
    delete: "Delete account",
  };
</script>

{#snippet confirm()}
  <label>
    Current password
    <input type="password" bind:value={password} autocomplete="current-password" required />
  </label>
  <label>
    Code from the app or recovery code
    <input
      type="text"
      bind:value={code}
      autocomplete="one-time-code"
      autocapitalize="characters"
      spellcheck="false"
      maxlength="64"
      required
    />
  </label>
{/snippet}

{#snippet actions(label: string, danger = false)}
  {#if error}
    <p class="error" role="alert">{error}</p>
  {/if}
  <div class="actions">
    <button type="submit" class:danger disabled={busy}>{label}</button>
    <button type="button" class="secondary" onclick={() => go({ kind: "menu" })}>Back</button>
  </div>
{/snippet}

<Modal title={TITLES[step.kind]} {onclose}>
  {#if step.kind === "menu"}
    <div class="menu">
      <p>Signed in as <strong>{username}</strong>.</p>
      <button type="button" class="secondary" onclick={() => go({ kind: "username" })}>
        Change username
      </button>
      <button type="button" class="secondary" onclick={() => go({ kind: "password" })}>
        Change password
      </button>
      <button type="button" class="secondary" onclick={() => go({ kind: "totp" })}>
        Set up two-factor again
      </button>
      <button type="button" class="secondary danger-text" onclick={() => go({ kind: "delete" })}>
        Delete account
      </button>
    </div>
  {:else if step.kind === "username"}
    <form onsubmit={changeUsername}>
      <UsernameInput bind:value={newUsername} label="New username" autocomplete="off" />
      <p class="hint">
        Groups see the new name. Invitations go to the new name from now on.
      </p>
      {@render confirm()}
      {@render actions("Change")}
    </form>
  {:else if step.kind === "password"}
    <form onsubmit={changePassword}>
      <label>
        New password (at least {MIN_PASSWORD} characters)
        <input
          type="password"
          bind:value={newPassword}
          autocomplete="new-password"
          minlength={MIN_PASSWORD}
          maxlength="1024"
          required
        />
      </label>
      <label>
        Repeat new password
        <input type="password" bind:value={repeat} autocomplete="new-password" required />
      </label>
      {@render confirm()}
      <p class="hint">All other devices will be signed out.</p>
      {@render actions("Change password")}
    </form>
  {:else if step.kind === "totp"}
    <form onsubmit={startTotp}>
      <p>
        For a new authenticator app or new recovery codes. The current code stays valid until the
        new one is confirmed. After that all other devices are signed out.
      </p>
      {@render confirm()}
      {@render actions("Continue")}
    </form>
  {:else if step.kind === "totpConfirm"}
    <form onsubmit={confirmTotp}>
      <TotpSecret setup={step.setup} />
      <label>
        Code from the app (new entry)
        <!-- svelte-ignore a11y_autofocus -->
        <input
          type="text"
          bind:value={newCode}
          autocomplete="one-time-code"
          inputmode="numeric"
          maxlength="16"
          autofocus
          required
        />
      </label>
      {@render actions("Confirm")}
    </form>
  {:else if step.kind === "totpCodes"}
    <RecoveryCodes codes={step.codes} page={false} onDone={onclose} />
  {:else if step.kind === "delete"}
    <form onsubmit={deleteAccount}>
      <p>
        The account <strong>{username}</strong> is permanently deleted with all its own folders,
        bookmarks and images. You leave all groups.
      </p>
      {#if lastMemberOf.length > 0}
        <div class="warning" role="alert">
          <p>You are the last member of these groups. They are permanently deleted with all their folders and links:</p>
          <ul>
            {#each lastMemberOf as group (group.id)}
              <li>{group.name}</li>
            {/each}
          </ul>
        </div>
      {/if}
      {@render confirm()}
      {@render actions("Delete account permanently", true)}
    </form>
  {/if}
</Modal>

<style>
  form,
  .menu {
    display: grid;
    gap: 1rem;
  }

  .menu {
    gap: 0.5rem;
  }

  .menu p {
    margin-bottom: 0.5rem;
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

  .danger-text {
    color: var(--danger);
  }

  .warning {
    padding: 0.75rem 1rem;
    border-left: 3px solid var(--danger);
    background: var(--bg);
  }

  .warning ul {
    margin: 0.5rem 0 0;
    padding-left: 1.25rem;
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
  }
</style>
