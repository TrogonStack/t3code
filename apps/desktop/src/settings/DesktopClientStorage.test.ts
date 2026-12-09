import * as NodeServices from "@effect/platform-node/NodeServices";
import { assert, it } from "@effect/vitest";
import * as Effect from "effect/Effect";
import * as FileSystem from "effect/FileSystem";

import { readPreference, writePreference } from "./DesktopClientStorage.ts";

it.effect("persists only the selected mode and keeps unreadable preferences in memory", () =>
  Effect.gen(function* () {
    const fs = yield* FileSystem.FileSystem;
    const directory = yield* fs.makeTempDirectoryScoped({ prefix: "client-storage-" });
    const file = `${directory}/storage.json`;
    assert.equal(yield* readPreference(file), "persistent");
    yield* writePreference(file, "memory");
    assert.equal(yield* readPreference(file), "memory");
    assert.deepEqual(JSON.parse(yield* fs.readFileString(file)), { mode: "memory" });
    yield* writePreference(file, "persistent");
    assert.equal(yield* readPreference(file), "persistent");
    yield* fs.writeFileString(file, '{"mode":"future-mode"}');
    assert.equal(yield* readPreference(file), "memory");
    yield* fs.writeFileString(file, "not json");
    assert.equal(yield* readPreference(file), "memory");
  }).pipe(Effect.scoped, Effect.provide(NodeServices.layer)),
);
