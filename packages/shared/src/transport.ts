import { withNatsFetch } from "./natsFetch.ts";

type Fetch = typeof globalThis.fetch;

/** `t3Fetch` over an app's own `fetch`, for a platform whose native one behaves differently. */
export const makeT3Fetch = (platformFetch: Fetch): Fetch => withNatsFetch(platformFetch);

/**
 * `fetch` that reaches an environment over whichever route its address names. Code that loads from
 * an environment uses this instead of the global one, which knows only HTTP.
 */
export const t3Fetch: Fetch = makeT3Fetch(
  // oxlint-disable-next-line effecttsgo/global-fetch -- Read on each call, under any Effect.
  (input, init) => globalThis.fetch(input, init),
);

/** `t3WebSocket` over an app's own socket constructor. */
export const makeT3WebSocket = <Options, Socket>(
  open: (url: string, options?: Options) => Socket,
): ((url: string, options?: Options) => Socket) => open;

/** Opens a socket to an environment over whichever route its address names. */
export const t3WebSocket: (url: string) => WebSocket = makeT3WebSocket(
  (url: string) => new WebSocket(url),
);

/** For stream clients, which also run in web views and so take their transport from the app. */
export const t3Transport = { fetch: t3Fetch, openSocket: t3WebSocket };
