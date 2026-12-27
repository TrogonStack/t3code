import type { AssetCreateUrlResult, AssetResource } from "@t3tools/contracts/assets";
import type { EnvironmentId } from "@t3tools/contracts/baseSchemas";
import { t3Fetch } from "@t3tools/shared/transport";
import { PROJECT_FAVICON_FALLBACK_MARKER } from "@t3tools/shared/projectFavicon";
import * as Clock from "effect/Clock";
import * as Context from "effect/Context";
import * as Effect from "effect/Effect";
import * as Schema from "effect/Schema";
import * as Semaphore from "effect/Semaphore";

/** Where a platform keeps a downloaded asset so that its image and media views can load it. */
export interface AssetFileStore {
  /** Resolves a URL the platform can load. It ends in `name`, after the path or a `#/`. */
  readonly write: (file: {
    readonly name: string;
    readonly mimeType: string;
    readonly bytes: Uint8Array<ArrayBuffer>;
  }) => Promise<string>;
  readonly remove: (url: string) => void;
}

/** Null keeps asset URLs as signed, which a NATS route cannot load by URL. */
export const AssetFiles = Context.Reference<AssetFileStore | null>(
  "@t3tools/client-runtime/state/assetFiles",
  { defaultValue: () => null },
);

const ASSET_FILE_MAX_BYTES = 128 * 1024 * 1024;
const ASSET_FILES_MAX_BYTES = 384 * 1024 * 1024;
// A URL on screen is minted again every 30 minutes and dropped after 60 idle ones, so a file
// no mint has asked for in this long is no longer shown.
const ASSET_FILE_HELD_MS = 65 * 60_000;
const MAX_DOWNLOADS = 4;

// What views load by URL. Everything else is read with `fetch`, which reaches the route itself.
// HTML and other documents are left out on purpose: a local copy would lose the server's sandbox.
const LOADED_BY_URL = /^(?:(?:image|video|audio)\/|application\/pdf$)/;

const heldUrls = new Map<string, number>();

/** Keeps the file behind `url`, if it is one, until the returned release runs. */
export const holdAssetUrl = (url: string): (() => void) => {
  heldUrls.set(url, (heldUrls.get(url) ?? 0) + 1);
  return () => {
    const holds = (heldUrls.get(url) ?? 1) - 1;
    if (holds === 0) heldUrls.delete(url);
    else heldUrls.set(url, holds);
  };
};

const keyOf = (environmentId: EnvironmentId, resource: AssetResource, revision: string | null) =>
  JSON.stringify([environmentId, resource, revision]);

class AssetFileError extends Schema.TaggedError<AssetFileError>()("AssetFileError", {
  cause: Schema.Defect(),
}) {}

interface Entry {
  readonly url: string;
  readonly size: number;
  readonly etag: string | null;
  usedAt: number;
}

export function makeAssetFileCache(store: AssetFileStore) {
  // Least recently minted first.
  const entries = new Map<string, Entry>();
  const downloads = Semaphore.makeUnsafe(MAX_DOWNLOADS);
  let totalBytes = 0;
  let replaced = 0;

  const use = (key: string, entry: Entry, now: number) => {
    entry.usedAt = now;
    entries.delete(key);
    entries.set(key, entry);
    return entry.url;
  };

  const reserve = (size: number, now: number) => {
    for (const [key, entry] of entries) {
      if (totalBytes + size <= ASSET_FILES_MAX_BYTES) break;
      if (now - entry.usedAt < ASSET_FILE_HELD_MS) break;
      // While its environment is away nothing is minted, yet a view can still show it.
      if (heldUrls.has(new URL(entry.url).href)) continue;
      entries.delete(key);
      totalBytes -= entry.size;
      store.remove(entry.url);
    }
    if (totalBytes + size > ASSET_FILES_MAX_BYTES) return false;
    totalBytes += size;
    return true;
  };

  const load = async (input: {
    readonly key: string;
    readonly source: string;
    readonly name: string;
    readonly immutable: boolean;
    readonly now: number;
    readonly signal: AbortSignal;
  }): Promise<string | null> => {
    const { key, signal, now } = input;
    const known = entries.get(key);
    if (known !== undefined && input.immutable) return use(key, known, now);
    const head = await t3Fetch(input.source, { method: "HEAD", signal });
    const mimeType = head.headers.get("content-type")?.split(";", 1)[0]?.trim().toLowerCase();
    if (!head.ok || mimeType === undefined || !LOADED_BY_URL.test(mimeType)) return null;
    const etag = head.headers.get("etag");
    if (known !== undefined && etag !== null && known.etag === etag) return use(key, known, now);
    if (Number(head.headers.get("content-length")) > ASSET_FILE_MAX_BYTES) return null;
    // The file may have grown since, and mobile holds the whole answer before it can count it. One
    // byte over the limit is enough to tell.
    const response = await t3Fetch(input.source, {
      headers: { range: `bytes=0-${String(ASSET_FILE_MAX_BYTES)}` },
      signal,
    });
    if (!response.ok) return null;
    const bytes = new Uint8Array(await response.arrayBuffer());
    const size = bytes.byteLength;
    if (size > ASSET_FILE_MAX_BYTES || !reserve(size, now)) return null;
    const url = await store.write({ name: input.name, mimeType, bytes }).catch((cause: unknown) => {
      totalBytes -= size;
      throw cause;
    });
    const previous = entries.get(key);
    // The replaced file may still be on screen, so it ages out like any other.
    if (previous !== undefined) {
      entries.delete(key);
      entries.set(`${key}${(replaced += 1)}`, previous);
    }
    entries.set(key, { url, size, etag, usedAt: now });
    return url;
  };

  /** `asset` with a local URL, or as it was when it cannot or need not have one. */
  return Effect.fn("AssetFiles.localize")(function* (
    target: {
      readonly environmentId: EnvironmentId;
      readonly resource: AssetResource;
      readonly httpBaseUrl: string;
    },
    asset: AssetCreateUrlResult,
  ) {
    const fileName = asset.relativeUrl.slice(asset.relativeUrl.lastIndexOf("/") + 1);
    if (fileName === PROJECT_FAVICON_FALLBACK_MARKER) return asset;
    // Without a revision, only these names always mean the same bytes.
    const namesContent =
      target.resource._tag === "attachment" ||
      target.resource._tag === "tool-output-image" ||
      target.resource._tag === "project-favicon";
    const revision = asset.fileRevision ?? (namesContent ? fileName : null);
    const now = yield* Clock.currentTimeMillis;
    const url = yield* downloads.withPermit(
      Effect.tryPromise({
        try: (signal) =>
          load({
            key: keyOf(target.environmentId, target.resource, revision),
            source: new URL(asset.relativeUrl, target.httpBaseUrl).href,
            name: fileName.replaceAll(/[^\w.-]/g, "_").slice(-100),
            immutable: revision !== null,
            now,
            signal,
          }),
        catch: (cause) => new AssetFileError({ cause }),
      }).pipe(Effect.orElseSucceed(() => null)),
    );
    return url === null ? asset : { ...asset, relativeUrl: url };
  });
}
