/**
 * How a stream client reaches its environment. The clients also run inside mobile web views, which
 * have only the page's own `fetch` and socket, so an app that can do more passes its transport in.
 */
export interface StreamTransport {
  readonly fetch: typeof globalThis.fetch;
  readonly openSocket: (url: string) => WebSocket;
}

export const pageTransport: StreamTransport = {
  // oxlint-disable-next-line effecttsgo/global-fetch -- The page's own, read on each call.
  fetch: (input, init) => globalThis.fetch(input, init),
  openSocket: (url) => new WebSocket(url),
};
