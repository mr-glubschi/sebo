<script lang="ts">
  import { usernameInput } from "./library";

  interface Props {
    value: string;
    label?: string;
    autocomplete?: "username" | "off";
    autofocus?: boolean;
  }

  let { value = $bindable(), label = "Username", autocomplete = "username", autofocus = false }: Props =
    $props();
</script>

<label>
  {label}
  <!-- Usernames are always lowercase: uppercase letters are converted while typing. -->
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
    title="3–32 characters: lowercase letters a–z, digits and . _ -"
    required
  />
</label>
