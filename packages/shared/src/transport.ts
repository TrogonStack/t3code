import { sendNatsUpload, withNatsFetch } from "./natsFetch.ts";
import { isNatsRouteUrl } from "./natsRoute.ts";
import { withNatsWebSocket } from "./natsWebSocket.ts";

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
export const makeT3WebSocket = withNatsWebSocket;

/** Opens a socket to an environment over whichever route its address names. */
export const t3WebSocket: (url: string) => WebSocket = makeT3WebSocket(
  (url: string) => new WebSocket(url),
);

/** For stream clients, which also run in web views and so take their transport from the app. */
export const t3Transport = { fetch: t3Fetch, openSocket: t3WebSocket };

export interface T3Upload {
  readonly headers: Readonly<Record<string, string>>;
  /** Read only when the route cannot take the app's own uploader. */
  readonly body: () => Promise<ArrayBuffer>;
  readonly signal: AbortSignal;
  readonly onProgress: (fraction: number) => void;
  /** The app's own uploader, which streams from disk and reports progress. */
  readonly platformUpload: () => Promise<{ readonly status: number }>;
}

/** Posts a file to an environment, with progress, over whichever route its address names. */
export const t3Upload = async (
  url: string,
  input: T3Upload,
): Promise<{ readonly status: number }> => {
  if (platformCanLoad(url)) return input.platformUpload();
  const response = await sendNatsUpload(url, {
    headers: input.headers,
    body: new Uint8Array(await input.body()),
    signal: input.signal,
    onProgress: input.onProgress,
  });
  void response.body?.cancel().catch(() => undefined);
  return { status: response.status };
};

/** Whether an image view, a web view or a native loader can open the address by itself. */
export const platformCanLoad = (url: string): boolean => !isNatsRouteUrl(url);
