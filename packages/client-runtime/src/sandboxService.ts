import type { BrokerSandboxList, BrokerSandboxOffering } from "@t3tools/contracts/brokerSandbox";
import type {
  SandboxBrokerSummary,
  SandboxInventorySummary,
  SandboxProfileStatus,
  SandboxServiceStatus,
} from "@t3tools/contracts/sandboxService";
import type { ServerSandboxInventory } from "@t3tools/contracts/server";
import { mSource, msg, type M } from "gt-i18n";

export interface SandboxProfilePresentation {
  readonly profile: string;
  readonly providerLabel: string;
  readonly connectionLabel: string;
  readonly heartbeatLabel: string;
  readonly tone: "ok" | "neutral" | "warning";
  readonly checkedAt: string;
  readonly issues: ReadonlyArray<string>;
}

export interface SandboxServiceSection {
  readonly name: string;
  readonly description: string;
  readonly statusLabel: string;
  readonly tone: "neutral" | "warning";
  readonly issues: ReadonlyArray<string>;
  readonly details: ReadonlyArray<{ readonly label: string; readonly value: string }>;
  readonly profiles: ReadonlyArray<SandboxProfilePresentation>;
}

export interface SandboxServicePresentation {
  readonly sandboxes: SandboxServiceSection & {
    /** Set only when the environment has no sandbox connection and nothing left to manage. */
    readonly setupHint: string | null;
  };
  /** Null when the environment has no workspace pools or reservations. */
  readonly workspaces: SandboxServiceSection | null;
}

export function keyedSandboxProfiles(profiles: ReadonlyArray<SandboxProfilePresentation>) {
  const occurrences = new Map<string, number>();
  return profiles.map((profile) => {
    const identity = JSON.stringify([profile.providerLabel, profile.profile]);
    const occurrence = occurrences.get(identity) ?? 0;
    occurrences.set(identity, occurrence + 1);
    return { key: `${identity}:${occurrence}`, profile };
  });
}

/** The longest lifetime a create form offers, in minutes. */
export const sandboxMaxLifetimeMinutes = (offering: BrokerSandboxOffering | undefined) =>
  Math.min(60, Math.floor((offering?.maxLifetimeSeconds ?? 3600) / 60));

/** Undefined for a server that predates offerings, which takes a request without a provider. */
export const creatableSandboxOfferings = (list: BrokerSandboxList | null | undefined) =>
  list?.offerings?.filter((offering) => offering.unavailableReason === undefined);

export const canCreateSandbox = (list: BrokerSandboxList | null | undefined) =>
  list?.configured === true && creatableSandboxOfferings(list)?.length !== 0;

export function sandboxUnavailableReason(
  reason: NonNullable<BrokerSandboxOffering["unavailableReason"]>,
  resolve: M = mSource,
): string {
  switch (reason) {
    case "network-policy":
      return resolve(msg("Cannot block all network access, which every sandbox requires."));
    case "no-image":
      return resolve(msg("No sandbox image. Configure one on the managing environment."));
    case "lifetime-too-short":
      return resolve(msg("Maximum lifetime is under one minute, the shortest sandbox allowed."));
  }
}

function summarizeBroker({
  resources,
  offerings: _offerings,
  connection: _connection,
  ...configuration
}: BrokerSandboxList): SandboxBrokerSummary {
  return { ...configuration, recordedResourceCount: resources.length };
}

function summarizeInventory(inventory: ServerSandboxInventory): SandboxInventorySummary {
  const pools = new Map<string, number>();
  for (const project of inventory.projects) {
    pools.set(project.poolRoot, Math.max(pools.get(project.poolRoot) ?? 0, project.slotCount));
  }
  return {
    configured: inventory.configured,
    configurationStatus: inventory.configurationStatus,
    configuredPoolCount: pools.size,
    configuredSlotCount: [...pools.values()].reduce((total, slots) => total + slots, 0),
    executionModes: [...new Set(inventory.projects.map((project) => project.execution))],
    profiles: [
      ...new Set(
        inventory.projects.flatMap(({ profile }) =>
          profile !== null && /^[A-Za-z0-9_][A-Za-z0-9._-]{0,127}$/.test(profile) ? [profile] : [],
        ),
      ),
    ],
    recordedReservationCount: inventory.workspaces.length,
    recordedHostReservationCount: inventory.workspaces.filter(
      (workspace) => workspace.execution === "host",
    ).length,
    recordedVmReservationCount: inventory.workspaces.filter(
      (workspace) => workspace.execution === "darwin_vm",
    ).length,
    expiredReservationCount: inventory.workspaces.filter((workspace) => workspace.expired).length,
  };
}

function presentProfile(profile: SandboxProfileStatus, resolve: M): SandboxProfilePresentation {
  const { connection } = profile;
  const nats = profile.transport === "nats";
  const heartbeat = connection === "connected" ? profile.workerHeartbeat : "unknown";
  const issues: string[] = [];
  if (connection === "configuration-error") {
    issues.push(
      resolve(
        nats
          ? msg(
              "The sandbox broker credentials were refused or could not be read. Check the API key and NATS permissions.",
            )
          : msg("Check this profile's sandbox connection configuration."),
      ),
    );
  } else if (connection === "unreachable") {
    issues.push(
      resolve(
        nats
          ? msg("The sandbox broker did not answer.")
          : msg("The gateway could not be reached or authenticated."),
      ),
    );
  } else if (connection === "unsupported") {
    issues.push(
      resolve(
        nats
          ? msg("Update the sandbox broker to enable sandbox connection checks.")
          : msg("Update the Trogon CLI on this server to enable sandbox connection checks."),
      ),
    );
  } else if (heartbeat === "missing") {
    issues.push(resolve(msg("The gateway answered, but no recent worker heartbeat was reported.")));
  } else if (heartbeat === "unknown") {
    issues.push(resolve(msg("The gateway answered without worker heartbeat information.")));
  }
  return {
    profile: nats ? "NATS" : profile.profile,
    providerLabel:
      profile.provider === "darwin_vm"
        ? resolve(msg("macOS VM"))
        : (profile.providerName ?? profile.provider ?? resolve(msg("Sandbox connection"))),
    connectionLabel:
      connection === "connected"
        ? resolve(msg("Authenticated"))
        : connection === "configuration-error"
          ? resolve(msg("Configuration issue"))
          : connection === "unsupported"
            ? resolve(nats ? msg("Broker update required") : msg("CLI update required"))
            : resolve(msg("Unreachable")),
    heartbeatLabel:
      heartbeat === "seen"
        ? resolve(msg("Recent heartbeat at check"))
        : heartbeat === "missing"
          ? resolve(msg("No recent heartbeat at check"))
          : resolve(msg("Heartbeat not verified")),
    tone: connection === "connected" && heartbeat === "seen" ? "ok" : "warning",
    checkedAt: profile.checkedAt,
    issues,
  };
}

export function presentSandboxService(
  {
    broker: legacyBroker,
    inventory: legacyInventory,
    status,
  }: {
    readonly broker: BrokerSandboxList | null;
    readonly inventory: ServerSandboxInventory | null;
    readonly status?: SandboxServiceStatus | null;
  },
  resolve: M = mSource,
): SandboxServicePresentation {
  const broker =
    status != null ? status.broker : legacyBroker === null ? null : summarizeBroker(legacyBroker);
  const inventory =
    status != null
      ? status.inventory
      : legacyInventory === null
        ? null
        : summarizeInventory(legacyInventory);
  const profiles = status?.profiles ?? [];
  const usedByWorkspaces = ({ profile, transport }: SandboxProfileStatus) =>
    transport !== "nats" &&
    profile !== broker?.configuration?.profile &&
    inventory?.profiles.includes(profile) === true;
  return {
    sandboxes: presentSandboxes(
      broker,
      profiles.filter((profile) => !usedByWorkspaces(profile)),
      status ?? null,
      resolve,
    ),
    workspaces: presentWorkspaces(
      inventory,
      profiles.filter(usedByWorkspaces),
      status ?? null,
      resolve,
    ),
  };
}

function presentSection(
  {
    configuration,
    profiles: profileStatuses,
    issues,
    checked,
    ...section
  }: Pick<SandboxServiceSection, "name" | "description" | "issues" | "details"> & {
    readonly configuration: "ready" | "not-configured" | "error" | "unsupported" | "unknown";
    readonly profiles: ReadonlyArray<SandboxProfileStatus>;
    readonly checked: boolean;
  },
  resolve: M,
): SandboxServiceSection {
  const profiles = profileStatuses.map((profile) => presentProfile(profile, resolve));
  const warning = issues.length > 0 || profiles.some((profile) => profile.tone === "warning");
  const configurationLabel = () => {
    switch (configuration) {
      case "ready":
        return resolve(msg("Configured"));
      case "not-configured":
        return resolve(msg("Not set up"));
      case "error":
        return resolve(msg("Configuration issue"));
      case "unsupported":
        return resolve(msg("Not supported on this platform"));
      case "unknown":
        return resolve(msg("Status unavailable"));
    }
  };
  return {
    ...section,
    issues,
    profiles,
    statusLabel: warning
      ? resolve(checked ? msg("Needs attention") : msg("Configuration issue"))
      : profiles.length > 0
        ? resolve(msg("Checks passed"))
        : configurationLabel(),
    tone: warning ? "warning" : "neutral",
  };
}

function presentSandboxes(
  broker: SandboxBrokerSummary | null,
  profiles: ReadonlyArray<SandboxProfileStatus>,
  status: SandboxServiceStatus | null,
  resolve: M,
): SandboxServicePresentation["sandboxes"] {
  const configuration = broker?.configurationStatus ?? (broker?.configured ? "ready" : "unknown");
  const issues: string[] = [];
  if (configuration === "error")
    issues.push(resolve(msg("The sandbox configuration is invalid or unavailable.")));
  if (status?.issues.includes("broker-inventory"))
    issues.push(resolve(msg("The sandbox configuration could not be read.")));
  if (status?.issues.includes("profile-limit"))
    issues.push(
      resolve(
        msg(
          "Some configured profiles were not checked. Reduce the number of profiles to check them all.",
        ),
      ),
    );
  const details: Array<{ label: string; value: string }> = [];
  if (broker !== null && (broker.configured || broker.recordedResourceCount > 0)) {
    details.push(
      { label: resolve(msg("Sandboxes")), value: String(broker.recordedResourceCount) },
      {
        label: resolve(msg("Sandbox conversations")),
        value:
          broker.conversationConfigured === undefined
            ? resolve(msg("Not reported"))
            : broker.conversationConfigured
              ? resolve(msg("Configured"))
              : resolve(msg("Not set up")),
      },
    );
  }
  return {
    ...presentSection(
      {
        name: resolve(msg("Sandboxes")),
        description: resolve(msg("Run commands isolated from the rest of the machine.")),
        configuration,
        profiles,
        issues,
        details,
        checked: status !== null,
      },
      resolve,
    ),
    setupHint:
      configuration === "not-configured" && broker?.recordedResourceCount === 0
        ? resolve(msg("Connect this environment to a sandbox service to create them."))
        : null,
  };
}

function presentWorkspaces(
  inventory: SandboxInventorySummary | null,
  profiles: ReadonlyArray<SandboxProfileStatus>,
  status: SandboxServiceStatus | null,
  resolve: M,
): SandboxServiceSection | null {
  const issues: string[] = [];
  if (inventory?.configurationStatus === "error")
    issues.push(resolve(msg("The managed workspace configuration is invalid or unavailable.")));
  if (status?.issues.includes("workspace-inventory"))
    issues.push(resolve(msg("The managed workspace configuration could not be read.")));
  if (
    issues.length === 0 &&
    (inventory === null || (!inventory.configured && inventory.recordedReservationCount === 0))
  )
    return null;
  const details: Array<{ label: string; value: string }> = [];
  if (inventory !== null) {
    if (inventory.configurationStatus === "ready" && inventory.configured) {
      const host = inventory.executionModes.includes("host");
      const vm = inventory.executionModes.includes("darwin_vm");
      details.push(
        {
          label: resolve(msg("Workspace pools")),
          value: String(inventory.configuredPoolCount),
        },
        {
          label: resolve(msg("Workspace slots")),
          value: String(inventory.configuredSlotCount),
        },
        {
          label: resolve(msg("Runs on")),
          value:
            host && vm
              ? resolve(msg("Host and macOS VM"))
              : host
                ? resolve(msg("Host"))
                : vm
                  ? resolve(msg("macOS VM"))
                  : resolve(msg("None configured")),
        },
      );
    }
    details.push({
      label: resolve(msg("Reserved workspaces")),
      value: String(inventory.recordedReservationCount),
    });
    if (inventory.expiredReservationCount > 0)
      details.push({
        label: resolve(msg("Expired reservations")),
        value: String(inventory.expiredReservationCount),
      });
  }
  return presentSection(
    {
      name: resolve(msg("Thread workspaces")),
      description: resolve(msg("Give each thread its own copy of a project from a pool.")),
      configuration: inventory?.configurationStatus ?? "unknown",
      profiles,
      issues,
      details,
      checked: status !== null,
    },
    resolve,
  );
}
