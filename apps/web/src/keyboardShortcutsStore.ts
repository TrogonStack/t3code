import { create } from "zustand";

export const useKeyboardShortcutsStore = create<{ open: boolean }>(() => ({ open: false }));

export function setKeyboardShortcutsOpen(open: boolean): void {
  useKeyboardShortcutsStore.setState({ open });
}

export function toggleKeyboardShortcuts(): void {
  setKeyboardShortcutsOpen(!useKeyboardShortcutsStore.getState().open);
}
