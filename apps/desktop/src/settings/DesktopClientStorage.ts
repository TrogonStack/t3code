import { DesktopClientStorageModeSchema } from "@t3tools/contracts";
import * as Effect from "effect/Effect";
import * as FileSystem from "effect/FileSystem";
import * as Schema from "effect/Schema";
import { writeFileStringAtomically } from "@t3tools/shared/atomicWrite";

const Preference = Schema.fromJsonString(Schema.Struct({ mode: DesktopClientStorageModeSchema }));
const encodePreference = Schema.encodeEffect(Preference);

export class DesktopClientStorageConfigurationError extends Schema.TaggedError<DesktopClientStorageConfigurationError>()(
  "DesktopClientStorageConfigurationError",
  { message: Schema.String },
) {}

export class DesktopClientStorageError extends Schema.TaggedError<DesktopClientStorageError>()(
  "DesktopClientStorageError",
  { operation: Schema.Literals(["read", "write"]), cause: Schema.Defect() },
) {
  override get message(): string {
    return `Could not ${this.operation} the desktop client storage preference.`;
  }
}

export const readPreference = Effect.fn("desktop.clientStorage.readPreference")(function* (
  file: string,
) {
  const fs = yield* FileSystem.FileSystem;
  return yield* fs.readFileString(file).pipe(
    Effect.flatMap(Schema.decodeUnknownEffect(Preference)),
    Effect.map((preference) => preference.mode),
    Effect.catchIf(
      (error) => "reason" in error && error.reason._tag === "NotFound",
      () => Effect.succeed("persistent" as const),
    ),
    Effect.mapError((cause) => new DesktopClientStorageError({ operation: "read", cause })),
  );
});

export const writePreference = Effect.fn("desktop.clientStorage.writePreference")(function* (
  file: string,
  mode: typeof DesktopClientStorageModeSchema.Type,
) {
  const contents = yield* encodePreference({ mode });
  yield* writeFileStringAtomically({ filePath: file, contents }).pipe(
    Effect.mapError((cause) => new DesktopClientStorageError({ operation: "write", cause })),
  );
});
