import { AssetFiles } from "@t3tools/client-runtime/state/assets";
import { forgetNatsFile, serveNatsFile } from "@t3tools/shared/natsClient";
import * as Layer from "effect/Layer";

import { t3Platform, toArrayBuffer } from "./native.ts";

const ROOT = "nats-assets";
const paths = new Map<string, string>();
let emptied: Promise<void> | undefined;
let sequence = 0;

/** Keeps assets downloaded over a NATS route where native views and players can load them. */
export const layer = Layer.succeed(AssetFiles, {
  write: async ({ name, mimeType, bytes }) => {
    // Signed URLs are not kept across launches, so neither are their files.
    await (emptied ??= t3Platform().removeCacheFiles(ROOT));
    const id = (sequence += 1);
    const staged = `${ROOT}/${id}.part`;
    const path = `${ROOT}/${id}-${name}`;
    await t3Platform().writeCacheFileBytes(staged, toArrayBuffer(bytes));
    // Copying is the one call that returns a cache file's URL.
    const url = await t3Platform().copyCacheFile(staged, path);
    await t3Platform().removeCacheFiles(staged);
    paths.set(url, path);
    // Nitro UI's fetch does not read `file:` URLs.
    serveNatsFile(url, { mimeType, read: () => t3Platform().readCacheFileBytes(path) });
    return url;
  },
  remove: (url) => {
    const path = paths.get(url);
    if (path === undefined) return;
    paths.delete(url);
    forgetNatsFile(url);
    void t3Platform()
      .removeCacheFiles(path)
      .catch(() => undefined);
  },
});
