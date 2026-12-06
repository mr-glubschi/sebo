<script lang="ts">
  import type { TotpSetup } from "./bindings/TotpSetup";
  import QrCode from "./QrCode.svelte";

  let { setup }: { setup: TotpSetup } = $props();

  // In Vierergruppen, damit es sich abtippen lässt.
  const grouped = $derived(setup.secret.match(/.{1,4}/g)?.join(" ") ?? setup.secret);
</script>

<div class="secret">
  <p>Scanne den QR-Code mit einer Authenticator-App (z. B. Aegis, 2FAS, Google Authenticator).</p>
  <QrCode qr={setup.qr} label="QR-Code für die Authenticator-App" />
  <details>
    <summary>QR-Code lässt sich nicht scannen?</summary>
    <p>Gib diesen Schlüssel in der App von Hand ein (zeitbasiert, 6 Ziffern, 30 Sekunden):</p>
    <code>{grouped}</code>
  </details>
</div>

<style>
  .secret {
    display: grid;
    gap: 0.75rem;
  }

  p {
    margin: 0;
  }

  details p {
    margin: 0.5rem 0;
    font-size: 0.9rem;
  }

  code {
    display: block;
    font-size: 1rem;
    letter-spacing: 0.05em;
    overflow-wrap: anywhere;
    user-select: all;
  }
</style>
