import * as NodeServices from "@effect/platform-node/NodeServices";
import { assert, it } from "@effect/vitest";
import * as Effect from "effect/Effect";
import * as FileSystem from "effect/FileSystem";
import * as Layer from "effect/Layer";
import * as Result from "effect/Result";
import * as ServerConfig from "../config.ts";
import * as ComposerDrafts from "./ComposerDrafts.ts";

const layer = ComposerDrafts.layer.pipe(
  Layer.provideMerge(ServerConfig.layerTest(process.cwd(), { prefix: "private-drafts-" })),
  Layer.provide(NodeServices.layer),
);

it.effect("stores drafts on the server and rejects stale writes", () =>
  Effect.gen(function* () {
    const drafts = yield* ComposerDrafts.ComposerDrafts;
    assert.deepEqual(yield* drafts.read, { revision: 0, content: null });
    const content = JSON.stringify({ private: "server-only-draft" });
    assert.deepEqual(yield* drafts.save({ revision: 0, content }), { revision: 1, content });
    const stale = yield* Effect.result(drafts.save({ revision: 0, content: "stale" }));
    assert.isTrue(Result.isFailure(stale));
    assert.deepEqual(yield* drafts.read, { revision: 1, content });
    const fs = yield* FileSystem.FileSystem;
    const config = yield* ServerConfig.ServerConfig;
    assert.equal((yield* fs.stat(`${config.stateDir}/composer-drafts.json`)).mode & 0o777, 0o600);
  }).pipe(Effect.provide(Layer.merge(layer, NodeServices.layer))),
);

it.effect("rejects corrupt storage without overwriting it", () =>
  Effect.gen(function* () {
    const fs = yield* FileSystem.FileSystem;
    const config = yield* ServerConfig.ServerConfig;
    const drafts = yield* ComposerDrafts.ComposerDrafts;
    const file = `${config.stateDir}/composer-drafts.json`;
    yield* fs.makeDirectory(config.stateDir, { recursive: true });
    yield* fs.writeFileString(file, "corrupt");
    assert.isTrue(Result.isFailure(yield* Effect.result(drafts.read)));
    assert.isTrue(
      Result.isFailure(yield* Effect.result(drafts.save({ revision: 0, content: "replacement" }))),
    );
    assert.equal(yield* fs.readFileString(file), "corrupt");
  }).pipe(Effect.provide(Layer.merge(layer, NodeServices.layer))),
);

it.effect("serializes competing writes against the same revision", () =>
  Effect.gen(function* () {
    const drafts = yield* ComposerDrafts.ComposerDrafts;
    const results = yield* Effect.all(
      [
        Effect.result(drafts.save({ revision: 0, content: "first" })),
        Effect.result(drafts.save({ revision: 0, content: "second" })),
      ],
      { concurrency: "unbounded" },
    );
    assert.equal(results.filter(Result.isSuccess).length, 1);
    assert.equal((yield* drafts.read).revision, 1);
  }).pipe(Effect.provide(layer)),
);
