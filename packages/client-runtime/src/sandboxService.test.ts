import type { SandboxProfileStatus, SandboxServiceStatus } from "@t3tools/contracts/sandboxService";
import { describe, expect, it } from "vitest";

import { keyedSandboxProfiles, presentSandboxService } from "./sandboxService.ts";

const unconfiguredInventory = {
  configured: false,
  configurationStatus: "not-configured",
  configuredPoolCount: 0,
  configuredSlotCount: 0,
  executionModes: [],
  profiles: [],
  recordedReservationCount: 0,
  recordedHostReservationCount: 0,
  recordedVmReservationCount: 0,
  expiredReservationCount: 0,
} as const;
const profile = {
  profile: "remote",
  provider: "e2b",
  connection: "connected",
  workerHeartbeat: "seen",
  checkedAt: "2026-12-21T12:00:00Z",
} as const;

function checked(profileStatus: SandboxProfileStatus): SandboxServiceStatus {
  return {
    broker: {
      configured: true,
      configurationStatus: "ready",
      configuration: { provider: "e2b", profile: profileStatus.profile },
      recordedResourceCount: 0,
    },
    inventory: unconfiguredInventory,
    profiles: [profileStatus],
    issues: [],
  };
}

const present = (status: SandboxServiceStatus) =>
  presentSandboxService({ broker: null, inventory: null, status }).sandboxes;

describe("presentSandboxService", () => {
  it("keeps gateway authentication separate from a missing worker heartbeat", () => {
    const missing = present(checked({ ...profile, workerHeartbeat: "missing" }));
    expect(missing.statusLabel).toBe("Needs attention");
    expect(missing.profiles[0]).toMatchObject({
      connectionLabel: "Authenticated",
      heartbeatLabel: "No recent heartbeat at check",
      tone: "warning",
      checkedAt: profile.checkedAt,
    });
    const seen = present(checked(profile));
    expect(seen.statusLabel).toBe("Checks passed");
    expect(seen.profiles[0]?.tone).toBe("ok");
    const rows = keyedSandboxProfiles([...seen.profiles, ...missing.profiles]);
    expect(new Set(rows.map(({ key }) => key)).size).toBe(2);
    expect(
      keyedSandboxProfiles([...missing.profiles, ...seen.profiles]).map(({ key }) => key),
    ).toEqual(rows.map(({ key }) => key));
  });

  it("requires a CLI update instead of trusting heartbeat data without a verified connection", () => {
    const unsupported = present(checked({ ...profile, connection: "unsupported" }));
    expect(unsupported.statusLabel).toBe("Needs attention");
    expect(unsupported.profiles[0]).toMatchObject({
      connectionLabel: "CLI update required",
      heartbeatLabel: "Heartbeat not verified",
      tone: "warning",
      issues: ["Update the Trogon CLI on this server to enable sandbox connection checks."],
    });
  });

  it("does not substitute stale legacy configuration when a new snapshot cannot read it", () => {
    const result = presentSandboxService({
      broker: {
        configured: true,
        configurationStatus: "ready",
        configuration: { provider: "e2b", profile: "prior-profile" },
        resources: [],
      },
      inventory: null,
      status: { broker: null, inventory: null, profiles: [], issues: ["broker-inventory"] },
    });
    expect(result.sandboxes.statusLabel).toBe("Needs attention");
    expect(result.sandboxes.setupHint).toBeNull();
    expect(JSON.stringify(result)).not.toContain("prior-profile");
  });

  it("keeps workspace pools out of the sandbox status, and hides them when unused", () => {
    const status: SandboxServiceStatus = {
      broker: {
        configured: false,
        configurationStatus: "not-configured",
        recordedResourceCount: 0,
      },
      inventory: unconfiguredInventory,
      profiles: [],
      issues: [],
    };
    const unused = presentSandboxService({ broker: null, inventory: null, status });
    expect(unused.sandboxes).toMatchObject({ statusLabel: "Not set up", details: [] });
    expect(unused.sandboxes.setupHint).not.toBeNull();
    expect(unused.workspaces).toBeNull();

    const pooled = presentSandboxService({
      broker: null,
      inventory: null,
      status: {
        ...status,
        inventory: {
          ...unconfiguredInventory,
          configured: true,
          configurationStatus: "ready",
          configuredPoolCount: 1,
          configuredSlotCount: 4,
          executionModes: ["darwin_vm"],
          profiles: ["mac"],
        },
        profiles: [
          { ...profile, profile: "mac", provider: "darwin_vm", connection: "unreachable" },
        ],
      },
    });
    expect(pooled.sandboxes).toMatchObject({ statusLabel: "Not set up", profiles: [] });
    expect(pooled.workspaces).toMatchObject({
      statusLabel: "Needs attention",
      profiles: [{ profile: "mac", connectionLabel: "Unreachable" }],
    });
  });
});
