<script lang="ts">
  import type { Bookmark } from "./bindings/Bookmark";
  import { host, hue } from "./library";

  // Akzentfarben der Catppuccin-Palette für Platzhalter ohne Bild, je nach Hostname.
  const TINTS = [
    "rosewater",
    "flamingo",
    "pink",
    "mauve",
    "red",
    "maroon",
    "peach",
    "yellow",
    "green",
    "teal",
    "sky",
    "sapphire",
    "blue",
    "lavender",
  ];

  interface Props {
    bookmark: Bookmark;
    /** `image`: Vorschaubild, sonst Favicon groß. `icon`: nur Favicon. */
    kind: "image" | "icon";
  }

  let { bookmark, kind }: Props = $props();

  // Bilder, die nicht geladen werden konnten. Reihenfolge: OG-Bild → Favicon → Buchstabe.
  let failed = $state<string[]>([]);

  const shown = $derived.by(() => {
    if (kind === "image" && bookmark.image && !failed.includes(bookmark.image)) {
      return { type: "image" as const, src: bookmark.image };
    }
    if (bookmark.icon && !failed.includes(bookmark.icon)) {
      return { type: "icon" as const, src: bookmark.icon };
    }
    return { type: "letter" as const };
  });

  const letter = $derived(
    (bookmark.title.trim() || host(bookmark.url)).charAt(0).toLocaleUpperCase("de"),
  );

  function fail(src: string) {
    failed = [...failed, src];
  }
</script>

<div class="thumb {kind}" style:--tint={`var(--ctp-${TINTS[hue(host(bookmark.url)) % TINTS.length]})`}>
  {#if shown.type === "image"}
    <img class="cover" src={shown.src} alt="" loading="lazy" decoding="async" onerror={() => fail(shown.src)} />
  {:else if shown.type === "icon"}
    <img class="icon" src={shown.src} alt="" loading="lazy" decoding="async" onerror={() => fail(shown.src)} />
  {:else}
    <span class="letter" aria-hidden="true">{letter}</span>
  {/if}
</div>

<style>
  .thumb {
    display: grid;
    place-items: center;
    overflow: hidden;
    background: color-mix(in srgb, var(--tint) 22%, transparent);
    color: var(--text);
  }

  @media (prefers-color-scheme: dark) {
    .thumb {
      background: color-mix(in srgb, var(--tint) 16%, transparent);
      color: var(--tint);
    }
  }

  .thumb.image {
    width: 100%;
    aspect-ratio: 1.91 / 1;
  }

  .thumb.icon {
    width: 100%;
    height: 100%;
    border-radius: 6px;
  }

  .cover {
    width: 100%;
    height: 100%;
    object-fit: cover;
  }

  /* Favicon groß auf heller Fläche: viele Favicons sind für helle Seiten gemacht. */
  .image .icon {
    box-sizing: content-box;
    width: 48px;
    height: 48px;
    padding: 8px;
    background: var(--icon-bg);
    border-radius: 12px;
    box-shadow: 0 1px 3px color-mix(in srgb, var(--shadow) 15%, transparent);
  }

  .icon .icon {
    width: 100%;
    height: 100%;
    object-fit: contain;
  }

  /* Favicon auf hellem Grund, viele sind für helle Seiten gemacht. */
  .thumb.icon:has(img) {
    background: var(--icon-bg);
  }

  .letter {
    font-weight: 700;
    line-height: 1;
    user-select: none;
  }

  .image .letter {
    font-size: 2.5rem;
  }

  .icon .letter {
    font-size: 0.7em;
  }
</style>
