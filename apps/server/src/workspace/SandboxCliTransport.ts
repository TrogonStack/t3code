import { BrokerSandboxError } from "@t3tools/contracts/brokerSandbox";
import * as Effect from "effect/Effect";
import * as FileSystem from "effect/FileSystem";
import * as Option from "effect/Option";
import * as Path from "effect/Path";
import * as Schema from "effect/Schema";

import * as ProcessRunner from "../processRunner.ts";
import { parseSandboxDescription, type SandboxDescription } from "./SandboxDescribe.ts";
import {
  Deadline,
  LeaseId,
  type SandboxIdentity,
  type SandboxTransport,
  type SandboxTransportStatus,
} from "./SandboxTransport.ts";

const Grant = Schema.fromJsonString(
  Schema.Struct({ lease_id: LeaseId, provider: Schema.String, deadline: Deadline }),
);
const Lookup = Schema.fromJsonString(
  Schema.Struct({
    lease_id: LeaseId,
    provider: Schema.String,
    name: Schema.optional(Schema.String),
    status: Schema.String,
    deadline: Deadline,
  }),
);
const Removed = Schema.fromJsonString(
  Schema.Struct({ lease_id: LeaseId, outcome: Schema.Literal("deleted") }),
);
const ExitReceipt = Schema.fromJsonString(
  Schema.Struct({ exit_code: Schema.Int.check(Schema.isBetween({ minimum: 0, maximum: 255 })) }),
);
const decodeGrant = Schema.decodeEffect(Grant);
const decodeLookup = Schema.decodeEffect(Lookup);
const decodeRemoved = Schema.decodeEffect(Removed);
const decodeExitReceipt = Schema.decodeEffect(ExitReceipt);

const StatusReceipt = Schema.Struct({
  version: Schema.Literal(1),
  connection: Schema.Literals(["connected", "configuration-error", "unreachable", "unsupported"]),
  providers: Schema.Array(
    Schema.Struct({
      kind: Schema.String.check(Schema.isPattern(/^[a-z][a-z0-9_-]{0,63}$/)),
      live_workers: Schema.Int.check(
        Schema.isBetween({ minimum: 0, maximum: Number.MAX_SAFE_INTEGER }),
      ),
    }),
  ).check(Schema.isMaxLength(64)),
});
const decodeStatusReceipt = Schema.decodeUnknownOption(Schema.fromJsonString(StatusReceipt), {
  onExcessProperty: "error",
});

const invalidReceipt = (cause: unknown) =>
  new BrokerSandboxError({ category: "invalid-receipt", cause });

export const cliStatus = Effect.fn("SandboxCliTransport.status")(function* (
  binary: string,
  profile: string,
) {
  const runner = yield* ProcessRunner.ProcessRunner;
  const result = yield* runner
    .run({
      command: binary,
      args: ["--profile", profile, "--json", "status"],
      timeout: "5 seconds",
      timeoutBehavior: "timedOutResult",
      maxOutputBytes: 16 * 1024,
      outputMode: "truncate",
      stdin: "",
    })
    .pipe(Effect.result);
  const none = (connection: SandboxTransportStatus["connection"]): SandboxTransportStatus => ({
    connection,
    providers: [],
  });
  if (result._tag === "Failure")
    return none(result.failure._tag === "ProcessSpawnError" ? "unsupported" : "unreachable");
  const output = result.success;
  if (output.timedOut) return none("unreachable");
  const decoded =
    output.stdoutTruncated || output.stdoutInvalidUtf8
      ? Option.none()
      : decodeStatusReceipt(output.stdout);
  if (Option.isNone(decoded)) return none("unsupported");
  const receipt = decoded.value;
  const consistent =
    receipt.connection === "connected"
      ? output.code === 0 &&
        new Set(receipt.providers.map((provider) => provider.kind)).size ===
          receipt.providers.length
      : output.code !== null && output.code !== 0 && receipt.providers.length === 0;
  return consistent
    ? { connection: receipt.connection, providers: receipt.providers }
    : none("unsupported");
});

/** Drives the operator's `sandbox` CLI, which talks to the gateway. */
export const makeSandboxCliTransport = Effect.fn("SandboxCliTransport.make")(function* (input: {
  readonly binary: string;
  readonly profile: string;
}) {
  const { binary, profile } = input;
  const runner = yield* ProcessRunner.ProcessRunner;
  const fs = yield* FileSystem.FileSystem;
  const path = yield* Path.Path;
  const bound = (identity: SandboxIdentity) =>
    "binary" in identity && identity.binary === binary && identity.profile === profile
      ? Effect.void
      : Effect.fail(new BrokerSandboxError({ category: "configuration" }));
  const run = (args: readonly string[], creating = false) =>
    runner
      .run({
        command: binary,
        args: ["--profile", profile, "--json", ...args],
        timeout: creating ? "120 seconds" : "30 seconds",
        maxOutputBytes: 16 * 1024,
        outputMode: "truncate",
        stdin: "",
      })
      .pipe(Effect.mapError((cause) => new BrokerSandboxError({ category: "unavailable", cause })));
  return {
    identity: Effect.succeed({ binary, profile }),
    status: cliStatus(binary, profile).pipe(
      Effect.provideService(ProcessRunner.ProcessRunner, runner),
    ),
    describe: runner
      .run({
        command: binary,
        args: ["--profile", profile, "--json", "describe"],
        timeout: "5 seconds",
        timeoutBehavior: "timedOutResult",
        maxOutputBytes: 64 * 1024,
        outputMode: "truncate",
        stdin: "",
      })
      .pipe(
        Effect.result,
        Effect.map((result): SandboxDescription =>
          result._tag === "Failure" || result.success.timedOut
            ? { connection: "unreachable", providers: [] }
            : result.success.stdoutTruncated || result.success.stdoutInvalidUtf8
              ? { connection: "unsupported", providers: [] }
              : parseSandboxDescription(result.success.stdout, result.success.code),
        ),
      ),
    create: Effect.fn("SandboxCliTransport.create")(function* ({
      identity,
      name,
      provider,
      image,
      timeoutMs,
    }) {
      yield* bound(identity);
      const result = yield* run(
        [
          "create",
          "--provider",
          provider,
          "--image",
          image,
          "--name",
          name,
          "--timeout",
          String(timeoutMs),
          "--network-policy",
          "deny-all",
        ],
        true,
      );
      if (result.code !== 0) return yield* new BrokerSandboxError({ category: "unavailable" });
      const receipt = yield* decodeGrant(result.stdout).pipe(Effect.mapError(invalidReceipt));
      return {
        leaseId: receipt.lease_id,
        provider: receipt.provider,
        deadlineMs: receipt.deadline.secs_since_epoch * 1000,
      };
    }),
    find: Effect.fn("SandboxCliTransport.find")(function* (identity, name) {
      yield* bound(identity);
      const result = yield* run(["get", name]);
      if (result.code !== 0) {
        if (result.code === 1 && result.stderr.includes(`sandbox with name "${name}" not found`))
          return undefined;
        return yield* new BrokerSandboxError({ category: "unavailable" });
      }
      const receipt = yield* decodeLookup(result.stdout).pipe(Effect.mapError(invalidReceipt));
      return {
        leaseId: receipt.lease_id,
        provider: receipt.provider,
        ...(receipt.name === undefined ? {} : { name: receipt.name }),
        status: receipt.status,
        deadlineMs: receipt.deadline.secs_since_epoch * 1000,
      };
    }),
    exec: Effect.fn("SandboxCliTransport.exec")(function* (identity, leaseId, command) {
      yield* bound(identity);
      const tmp = yield* fs
        .makeTempDirectoryScoped({ prefix: "t3-sandbox-exec-" })
        .pipe(
          Effect.mapError((cause) => new BrokerSandboxError({ category: "unavailable", cause })),
        );
      const receiptPath = path.join(tmp, "exit.json");
      const result = yield* run([
        "exec",
        leaseId,
        "--exit-receipt",
        receiptPath,
        "--timeout",
        "20",
        "--",
        "/bin/sh",
        "-c",
        command,
      ]);
      const receipt = yield* fs.readFileString(receiptPath).pipe(
        Effect.flatMap(decodeExitReceipt),
        Effect.mapError((cause) => new BrokerSandboxError({ category: "unavailable", cause })),
      );
      if (result.code !== receipt.exit_code)
        return yield* new BrokerSandboxError({ category: "invalid-receipt" });
      return {
        stdout: result.stdout,
        stderr: result.stderr,
        exitCode: receipt.exit_code,
        truncated: result.stdoutTruncated || result.stderrTruncated,
      };
    }, Effect.scoped),
    remove: Effect.fn("SandboxCliTransport.remove")(function* (identity, leaseId) {
      yield* bound(identity);
      const result = yield* run(["remove", leaseId]);
      if (result.code !== 0) return yield* new BrokerSandboxError({ category: "unavailable" });
      const removed = yield* decodeRemoved(result.stdout).pipe(Effect.mapError(invalidReceipt));
      return removed.lease_id;
    }),
  } satisfies SandboxTransport;
});
