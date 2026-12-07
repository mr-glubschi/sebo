import { mount } from "svelte";
import App from "./App.svelte";
import "./app.css";
import { theme } from "./lib/theme.svelte";

// Apply the stored theme before the first paint.
theme.init();

const target = document.getElementById("app");
if (!target) throw new Error("Element #app fehlt");

export default mount(App, { target });

// Keep the app shell for the installed web app (not in development mode).
if ("serviceWorker" in navigator && import.meta.env.PROD) {
  navigator.serviceWorker.register("/sw.js").catch(() => {
    // Without a service worker SEBO works the same, just without installation.
  });
}
