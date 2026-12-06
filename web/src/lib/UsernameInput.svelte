<script lang="ts">
  import { usernameInput } from "./library";

  interface Props {
    value: string;
    label?: string;
    autocomplete?: "username" | "off";
    autofocus?: boolean;
  }

  let { value = $bindable(), label = "Benutzername", autocomplete = "username", autofocus = false }: Props =
    $props();
</script>

<label>
  {label}
  <!-- Benutzernamen sind immer klein: Grossbuchstaben werden beim Tippen umgewandelt. -->
  <!-- svelte-ignore a11y_autofocus -->
  <input
    type="text"
    {value}
    oninput={(event) => {
      value = usernameInput(event.currentTarget.value);
      event.currentTarget.value = value;
    }}
    {autocomplete}
    {autofocus}
    autocapitalize="none"
    spellcheck="false"
    minlength="3"
    maxlength="32"
    pattern="[a-z0-9._\-]+"
    title="3–32 Zeichen: Kleinbuchstaben a–z, Ziffern sowie . _ -"
    required
  />
</label>
