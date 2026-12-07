<script lang="ts">
  import { api, errorText, type Registration } from "./api";
  import TotpSecret from "./TotpSecret.svelte";
  import UsernameInput from "./UsernameInput.svelte";

  interface Props {
    onSuccess: (recoveryCodes: string[]) => void;
    oncancel: () => void;
  }

  let { onSuccess, oncancel }: Props = $props();

  /** From step 2: secret for the app; the account is only created with the code. */
  let pending = $state<Registration | null>(null);
  let username = $state("");
  let password = $state("");
  let repeat = $state("");
  let code = $state("");
  let error = $state("");
  let busy = $state(false);

  const MIN_PASSWORD = 12;

  async function start(event: SubmitEvent) {
    event.preventDefault();
    if (busy) return;
    if (password !== repeat) {
      error = "The passwords do not match.";
      return;
    }
    busy = true;
    error = "";
    try {
      pending = await api.register(username, password);
      password = "";
      repeat = "";
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }

  async function confirm(event: SubmitEvent) {
    event.preventDefault();
    if (busy || !pending) return;
    busy = true;
    error = "";
    try {
      const result = await api.confirmRegistration(pending.token, code);
      onSuccess(result.recovery_codes);
    } catch (e) {
      error = errorText(e);
      code = "";
    } finally {
      busy = false;
    }
  }
</script>

<main class="card">
  <h1>Create account</h1>

  {#if !pending}
    <form onsubmit={start}>
      <UsernameInput bind:value={username} autofocus />
      <p class="hint">3–32 characters: lowercase letters, digits and . _ -</p>

      <label>
        Password (at least {MIN_PASSWORD} characters)
        <input
          type="password"
          bind:value={password}
          autocomplete="new-password"
          minlength={MIN_PASSWORD}
          maxlength="1024"
          required
        />
      </label>
      <label>
        Repeat password
        <input type="password" bind:value={repeat} autocomplete="new-password" required />
      </label>

      {#if error}
        <p class="error" role="alert">{error}</p>
      {/if}

      <div class="actions">
        <button type="submit" disabled={busy}>{busy ? "Continue …" : "Continue"}</button>
        <button type="button" class="secondary" onclick={oncancel}>Back to sign-in</button>
      </div>
    </form>
  {:else}
    <form onsubmit={confirm}>
      <p>
        Two-factor authentication is required. The account <strong>{username}</strong> is only
        created once you confirm a code from the app (within 15 minutes).
      </p>
      <TotpSecret setup={pending} />
      <label>
        Code from the app
        <!-- svelte-ignore a11y_autofocus -->
        <input
          type="text"
          bind:value={code}
          autocomplete="one-time-code"
          inputmode="numeric"
          maxlength="16"
          autofocus
          required
        />
      </label>

      {#if error}
        <p class="error" role="alert">{error}</p>
      {/if}

      <div class="actions">
        <button type="submit" disabled={busy}>{busy ? "Checking …" : "Create account"}</button>
        <button type="button" class="secondary" onclick={oncancel}>Cancel</button>
      </div>
    </form>
  {/if}
</main>

<style>
  .card {
    width: min(100%, 26rem);
    margin: 6vh auto 0;
    padding: 2rem 1.5rem;
    background: var(--surface);
    border: 1px solid var(--border);
    border-radius: var(--radius);
  }

  h1 {
    margin: 0 0 1.5rem;
    font-size: 1.4rem;
  }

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
    margin-top: -0.6rem;
    color: var(--muted);
    font-size: 0.8rem;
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
