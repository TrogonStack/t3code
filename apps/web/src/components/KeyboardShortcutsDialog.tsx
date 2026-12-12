import { useAtomValue } from "@effect/atom-react";
import type { KeybindingWhenNode } from "@t3tools/contracts";
import { msg, type Msg, T, useMessages } from "gt-react";

import { useClientSettings } from "../hooks/useSettings";
import { setKeyboardShortcutsOpen, useKeyboardShortcutsStore } from "../keyboardShortcutsStore";
import { primaryServerKeybindingsAtom } from "../state/server";
import {
  buildKeybindingRows,
  commandLabel,
  groupKeybindingRows,
} from "./settings/KeybindingsSettings.logic";
import { Badge } from "./ui/badge";
import { Dialog, DialogHeader, DialogPanel, DialogPopup, DialogTitle } from "./ui/dialog";
import { Kbd } from "./ui/kbd";

const CONTEXT_LABELS: Record<string, string | Msg> = {
  terminalFocus: msg({ context: "keyboard shortcut context tag" })`Terminal`,
  previewFocus: msg({ context: "keyboard shortcut context tag" })`Preview`,
  composerFocus: msg({ context: "keyboard shortcut context tag" })`Composer`,
  modelPickerOpen: msg({ context: "keyboard shortcut context tag" })`Model picker`,
  usagePageOpen: msg({ context: "keyboard shortcut context tag" })`Usage`,
  rightPanelOpen: msg({ context: "keyboard shortcut context tag" })`Right panel`,
};

function requiredContexts(node: KeybindingWhenNode | undefined, into: Set<string>): Set<string> {
  if (node?.type === "identifier" && CONTEXT_LABELS[node.name]) into.add(node.name);
  if (node?.type === "and") {
    requiredContexts(node.left, into);
    requiredContexts(node.right, into);
  }
  return into;
}

function KeyboardShortcutsList() {
  const m = useMessages();
  const keybindings = useAtomValue(primaryServerKeybindingsAtom);
  const sendShortcut = useClientSettings((settings) => settings.sendShortcut);
  const rows = buildKeybindingRows(keybindings, navigator.platform, sendShortcut, m).filter(
    (row) => row.previewLabels.length > 0,
  );
  return groupKeybindingRows(rows).map((group) => (
    <section key={group.id} className="space-y-1.5">
      <h3 className="font-medium text-muted-foreground text-xs">{m(group.title)}</h3>
      <ul className="space-y-1">
        {group.rows.map((row) => (
          <li key={row.id} className="flex items-center justify-between gap-3 text-sm">
            <span className="flex min-w-0 items-center gap-2">
              <span className="truncate">{commandLabel(row.command, m)}</span>
              {[...requiredContexts(row.binding.whenAst, new Set())].map((context) => (
                <Badge key={context} size="sm" variant="secondary">
                  {m(CONTEXT_LABELS[context]!)}
                </Badge>
              ))}
            </span>
            <span className="flex shrink-0 gap-1">
              {row.previewLabels.map((label) => (
                <Kbd key={label}>{label}</Kbd>
              ))}
            </span>
          </li>
        ))}
      </ul>
    </section>
  ));
}

export function KeyboardShortcutsDialog() {
  const open = useKeyboardShortcutsStore((state) => state.open);
  return (
    <Dialog open={open} onOpenChange={setKeyboardShortcutsOpen}>
      <DialogPopup className="sm:max-w-xl">
        <DialogHeader>
          <DialogTitle>
            <T>Keyboard shortcuts</T>
          </DialogTitle>
        </DialogHeader>
        <DialogPanel>{open && <KeyboardShortcutsList />}</DialogPanel>
      </DialogPopup>
    </Dialog>
  );
}
