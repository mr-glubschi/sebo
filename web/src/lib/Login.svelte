<script lang="ts">
  import { api, errorText } from "./api";
  import Register from "./Register.svelte";
  import UsernameInput from "./UsernameInput.svelte";

  interface Props {
    /** Können sich neue Benutzer selbst ein Konto erstellen? */
    registration: boolean;
    onSuccess: (recoveryCodes: string[] | undefined) => void;
  }

  let { registration, onSuccess }: Props = $props();

  let registering = $state(false);
  let username = $state("");
  let password = $state("");
  let code = $state("");
  let error = $state("");
  let busy = $state(false);

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    if (busy) return;
    busy = true;
    error = "";
    try {
      const result = await api.login(username, password, code);
      password = "";
      code = "";
      onSuccess(result.recovery_codes);
    } catch (e) {
      error = errorText(e);
      code = "";
    } finally {
      busy = false;
    }
  }
</script>

{#if registering}
  <Register onSuccess={(codes) => onSuccess(codes)} oncancel={() => (registering = false)} />
{:else}
  <main class="card">
    <h1>SEBO</h1>

    <form onsubmit={submit}>
      <UsernameInput bind:value={username} />

      <label>
        Passwort
        <input type="password" bind:value={password} autocomplete="current-password" required />
      </label>

      <label>
        Code aus der App oder Wiederherstellungscode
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

      {#if error}
        <p class="error" role="alert">{error}</p>
      {/if}

      <button type="submit" disabled={busy}>{busy ? "Anmelden …" : "Anmelden"}</button>
    </form>

    {#if registration}
      <div class="register">
        <span>Noch kein Konto?</span>
        <button type="button" class="secondary" onclick={() => (registering = true)}>
          Konto erstellen
        </button>
      </div>
    {/if}
  </main>
{/if}

<style>
  .card {
    width: min(100%, 24rem);
    margin: 10vh auto 0;
    padding: 2rem 1.5rem;
    background: var(--surface);
    border: 1px solid var(--border);
    border-radius: var(--radius);
  }

  h1 {
    margin: 0 0 1.5rem;
    color: var(--accent);
    text-align: center;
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

  .error {
    margin: 0;
    color: var(--danger);
  }

  .register {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 0.5rem;
    margin-top: 1.5rem;
    padding-top: 1rem;
    border-top: 1px solid var(--border);
    font-size: 0.9rem;
    color: var(--muted);
  }
</style>
