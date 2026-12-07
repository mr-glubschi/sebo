// Context menu: via right-click (mouse, context menu key) or the ⋯ button (touch).
// There is only one menu at a time, shown by <ContextMenu> in Home.

import type { IconName } from "./Icon.svelte";

export interface MenuItem {
  label: string;
  icon: IconName;
  /** Filled icon (e.g. the star for favorites). */
  filled?: boolean;
  danger?: boolean;
  action: () => void;
}

export interface OpenMenu {
  x: number;
  y: number;
  items: MenuItem[];
  /** Gets the focus back after closing. */
  trigger: HTMLElement | null;
}

class MenuState {
  open = $state<OpenMenu | null>(null);

  /**
   * Opens the menu at the pointer position or, without a position (keyboard,
   * button), below the triggering element.
   */
  show(event: MouseEvent, items: MenuItem[], trigger?: HTMLElement) {
    event.preventDefault();
    event.stopPropagation();
    const element = trigger ?? (event.currentTarget as HTMLElement | null);
    let x = event.clientX;
    let y = event.clientY;
    // Keyboard or button: no meaningful pointer position.
    if (trigger || (x === 0 && y === 0)) {
      const rect = element?.getBoundingClientRect();
      if (rect) {
        x = trigger ? rect.right : rect.left + 16;
        y = trigger ? rect.bottom : rect.top + rect.height / 2;
      }
    }
    this.open = { x, y, items, trigger: element };
  }

  close(restoreFocus = false) {
    const trigger = this.open?.trigger;
    this.open = null;
    if (restoreFocus && trigger?.isConnected) trigger.focus();
  }
}

export const menu = new MenuState();
