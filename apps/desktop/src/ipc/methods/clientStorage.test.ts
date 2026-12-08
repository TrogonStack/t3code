import * as NodeServices from "@effect/platform-node/NodeServices";
import { assert, it } from "@effect/vitest";
import * as Effect from "effect/Effect";
import * as FileSystem from "effect/FileSystem";
import * as Exit from "effect/Exit";
import * as Layer from "effect/Layer";
import * as DesktopEnvironment from "../../app/DesktopEnvironment.ts";
import * as DesktopLifecycle from "../../app/DesktopLifecycle.ts";
import * as DesktopShutdown from "../../app/DesktopShutdown.ts";
import * as DesktopState from "../../app/DesktopState.ts";
import * as ElectronApp from "../../electron/ElectronApp.ts";
import * as ElectronTheme from "../../electron/ElectronTheme.ts";
import * as DesktopWindow from "../../window/DesktopWindow.ts";
import { readPreference } from "../../settings/DesktopClientStorage.ts";
import { getClientStorage, setClientStorage } from "./clientStorage.ts";

it.effect("saves the mode before relaunch and rejects managed or invalid changes", () =>
  Effect.gen(function* () {
    const fs = yield* FileSystem.FileSystem;
    const directory = yield* fs.makeTempDirectoryScoped({ prefix: "client-storage-ipc-" });
    const file = `${directory}/storage.json`;
    const reasons: string[] = [];
    const environment = DesktopEnvironment.DesktopEnvironment.of({
      privateClient: false,
      clientStorageManaged: false,
      clientStoragePreferencePath: file,
    } as DesktopEnvironment.DesktopEnvironment["Service"]);
    const services = Layer.mergeAll(
      Layer.succeed(DesktopEnvironment.DesktopEnvironment, environment),
      Layer.mock(DesktopLifecycle.DesktopLifecycle, {
        relaunch: (reason) =>
          Effect.gen(function* () {
            assert.equal(yield* readPreference(file), "memory");
            reasons.push(reason);
          }).pipe(Effect.provideService(FileSystem.FileSystem, fs), Effect.orDie),
      }),
      DesktopShutdown.layer,
      DesktopState.layer,
      Layer.mock(ElectronApp.ElectronApp, {}),
      Layer.mock(ElectronTheme.ElectronTheme, {}),
      Layer.mock(DesktopWindow.DesktopWindow, {}),
    );
    yield* Effect.gen(function* () {
      assert.deepEqual(yield* getClientStorage.handler(), { mode: "persistent", managed: false });
      yield* setClientStorage.handler("persistent");
      assert.isFalse(yield* fs.exists(file));
      yield* setClientStorage.handler("memory");
      assert.deepEqual(reasons, ["clientStorage=memory"]);
      assert.isTrue(Exit.isFailure(yield* Effect.exit(setClientStorage.handler("invalid"))));
      const managed = yield* Effect.exit(
        setClientStorage.handler("memory").pipe(
          Effect.provideService(DesktopEnvironment.DesktopEnvironment, {
            ...environment,
            clientStorageManaged: true,
          }),
        ),
      );
      assert.isTrue(Exit.isFailure(managed));
      assert.deepEqual(reasons, ["clientStorage=memory"]);
    }).pipe(Effect.provide(services));
  }).pipe(Effect.scoped, Effect.provide(NodeServices.layer)),
);
