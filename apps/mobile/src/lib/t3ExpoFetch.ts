import { makeT3Fetch } from "@t3tools/shared/transport";
import { fetch } from "expo/fetch";

/**
 * `t3Fetch` over Expo's `fetch`, which streams bodies, reads `file:` URLs and honors
 * `redirect: "error"`. React Native's global one does none of these.
 */
export const t3ExpoFetch = makeT3Fetch(((input, init) =>
  fetch(input as string, init as Parameters<typeof fetch>[1])) as typeof globalThis.fetch);
