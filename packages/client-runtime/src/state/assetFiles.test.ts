import { describe, expect, it } from "@effect/vitest";
import { EnvironmentId, ThreadId } from "@t3tools/contracts/baseSchemas";
import * as Effect from "effect/Effect";
import { afterEach, vi } from "vite-plus/test";

import { makeAssetFileCache } from "./assetFiles.ts";

const target = {
  environmentId: EnvironmentId.make("env-1"),
  resource: {
    _tag: "media-file" as const,
    threadId: ThreadId.make("thread-1"),
    path: "/tmp/shot.png",
  },
  httpBaseUrl: "https://host.test/",
};

const signed = (signature: string, fileRevision: string) => ({
  relativeUrl: `/api/assets/${signature}/shot.png`,
  expiresAt: 0,
  fileRevision,
});

afterEach(() => vi.unstubAllGlobals());

describe("asset files for a NATS route", () => {
  it.effect("keeps one copy across re-mints and leaves documents to the server", () =>
    Effect.gen(function* () {
      let downloads = 0;
      let type = "image/png";
      vi.stubGlobal("fetch", async (_url: string, init?: RequestInit) => {
        if (init?.method !== "HEAD") downloads += 1;
        return new Response("bytes", { headers: { "content-type": type } });
      });
      let written = 0;
      const removed: Array<string> = [];
      const localize = makeAssetFileCache({
        write: async () => `local:${(written += 1)}`,
        remove: (url) => removed.push(url),
      });
      const run = (asset: ReturnType<typeof signed>) =>
        Effect.map(localize(target, asset), (result) => result.relativeUrl);

      expect(yield* run(signed("first", "r1"))).toBe("local:1");
      expect(yield* run(signed("second", "r1"))).toBe("local:1");
      expect(yield* run(signed("third", "r2"))).toBe("local:2");
      expect(downloads).toBe(2);
      // The first copy may still be on screen.
      expect(removed).toEqual([]);

      type = "text/html";
      expect(yield* run(signed("fourth", "r3"))).toBe("/api/assets/fourth/shot.png");
      expect(downloads).toBe(2);
    }),
  );
});
