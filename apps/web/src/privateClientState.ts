import { msg } from "gt-react";
import { m } from "./i18n/messages";
import { useSyncExternalStore } from "react";

export const isPrivateClient =
  typeof window !== "undefined" && window.desktopBridge?.privateClient === true;
type Status = {
  phase: "loading" | "ready" | "saving" | "error";
  hydrated: boolean;
  dirty: boolean;
  message: string;
};
let status: Status = {
  phase: isPrivateClient ? "loading" : "ready",
  hydrated: !isPrivateClient,
  dirty: false,
  message: m(msg("Connect to the server to load drafts.")),
};
const listeners = new Set<() => void>();

export function setPrivateClientStatus(patch: Partial<Status>) {
  status = { ...status, ...patch };
  for (const listener of listeners) listener();
}

export function getPrivateClientStatus() {
  return status;
}

export function usePrivateClientStatus() {
  return useSyncExternalStore((listener) => {
    listeners.add(listener);
    return () => {
      listeners.delete(listener);
    };
  }, getPrivateClientStatus);
}
