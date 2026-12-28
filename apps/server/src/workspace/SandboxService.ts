import type { SandboxProfileStatus, SandboxServiceStatus } from "@t3tools/contracts/sandboxService";
import * as Clock from "effect/Clock";
import * as Context from "effect/Context";
import * as DateTime from "effect/DateTime";
import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";

import * as ProcessRunner from "../processRunner.ts";
import * as BrokerSandboxes from "./BrokerSandboxes.ts";
import * as ManagedWorkspaceSlots from "./ManagedWorkspaceSlots.ts";
import { cliStatus } from "./SandboxCliTransport.ts";
import type { SandboxStatusTarget } from "./SandboxStatusTarget.ts";

/** The status as released clients can decode it: E2B and macOS VM only. */
export function legacyStatus(status: SandboxServiceStatus): SandboxServiceStatus {
  const { broker } = status;
  let legacyBroker = broker;
  if (broker?.configuration !== undefined && broker.configuration.provider !== "e2b") {
    const { configuration: _, ...rest } = broker;
    legacyBroker = rest;
  }
  return {
    ...status,
    broker: legacyBroker,
    profiles: status.profiles.filter(
      (entry) => entry.provider === "e2b" || entry.provider === "darwin_vm",
    ),
  };
}

export class SandboxService extends Context.Service<
  SandboxService,
  {
    readonly status: Effect.Effect<SandboxServiceStatus>;
  }
>()("t3/workspace/SandboxService") {}

const make = Effect.gen(function* () {
  const broker = yield* BrokerSandboxes.BrokerSandboxes;
  const workspaces = yield* ManagedWorkspaceSlots.ManagedWorkspaceSlots;
  const runner = yield* ProcessRunner.ProcessRunner;
  const probe = Effect.fn("SandboxService.probe")(function* (
    targets: ReadonlyArray<SandboxStatusTarget>,
    brokerNames: Effect.Effect<ReadonlyMap<string, string>>,
    broker: SandboxStatusTarget | undefined,
  ) {
    const target = targets[0]!;
    const { connection, providers } = yield* (
      target.nats ??
      cliStatus(target.binary, target.profile).pipe(
        Effect.provideService(ProcessRunner.ProcessRunner, runner),
      )
    );
    const checkedAt = DateTime.formatIso(DateTime.makeUnsafe(yield* Clock.currentTimeMillis));
    const names =
      broker !== undefined && connection === "connected"
        ? yield* brokerNames
        : new Map<string, string>();
    const live = providers.filter((entry) => entry.live_workers > 0).map((entry) => entry.kind);
    return targets.map(({ profile, provider: configured }) => {
      // An unrestricted profile names its provider only when exactly one is live.
      const provider = configured ?? (live.length === 1 ? live[0] : undefined);
      const providerName =
        provider === "darwin_vm"
          ? undefined
          : provider === undefined
            ? live.map((kind) => names.get(kind) ?? kind).join(", ") || undefined
            : (names.get(provider) ?? (provider === "e2b" ? "E2B" : provider));
      return {
        profile,
        ...(provider === undefined ? {} : { provider }),
        ...(providerName === undefined ? {} : { providerName }),
        ...(target.nats === undefined ? {} : { transport: "nats" as const }),
        connection,
        checkedAt,
        workerHeartbeat:
          connection === "connected"
            ? (provider === undefined ? live.length > 0 : live.includes(provider))
              ? ("seen" as const)
              : ("missing" as const)
            : ("unknown" as const),
      } satisfies SandboxProfileStatus;
    });
  });
  const status = Effect.gen(function* () {
    const [brokerResult, workspaceResult] = yield* Effect.all(
      [broker.statusSnapshot.pipe(Effect.result), workspaces.statusSnapshot.pipe(Effect.result)],
      { concurrency: 2 },
    );
    const issues: Array<SandboxServiceStatus["issues"][number]> = [];
    if (brokerResult._tag === "Failure") issues.push("broker-inventory");
    if (workspaceResult._tag === "Failure") issues.push("workspace-inventory");
    const targets = [
      ...(brokerResult._tag === "Success" ? brokerResult.success.targets : []),
      ...(workspaceResult._tag === "Success" ? workspaceResult.success.targets : []),
    ];
    const groups = new Map<string, SandboxStatusTarget[]>();
    for (const target of targets) {
      const key = `${target.binary.length}:${target.binary}${target.profile}`;
      const group = groups.get(key) ?? [];
      if (!group.some((existing) => existing.provider === target.provider)) group.push(target);
      groups.set(key, group);
    }
    if (groups.size > 4) issues.push("profile-limit");
    const brokerTargets = brokerResult._tag === "Success" ? brokerResult.success.targets : [];
    const profiles = (yield* Effect.forEach(
      [...groups.values()].slice(0, 4),
      (group) =>
        probe(
          group,
          broker.providerNames,
          group.find((target) => brokerTargets.includes(target)),
        ),
      { concurrency: 2 },
    )).flat();
    return {
      broker: brokerResult._tag === "Success" ? brokerResult.success.broker : null,
      inventory: workspaceResult._tag === "Success" ? workspaceResult.success.inventory : null,
      profiles,
      issues,
    } satisfies SandboxServiceStatus;
  });
  return SandboxService.of({ status });
});

export const layer = Layer.effect(SandboxService, make);
