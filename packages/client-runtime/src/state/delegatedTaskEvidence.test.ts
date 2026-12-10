import * as DateTime from "effect/DateTime";
import * as Duration from "effect/Duration";
import { describe, expect, it } from "vite-plus/test";

import {
  delegatedTaskEvidence,
  delegatedTaskStallMinutes,
  delegatedTaskStallOptions,
  pickDelegatedTaskEvidence,
} from "./delegatedTaskEvidence.ts";

const at = (iso: string) => DateTime.makeUnsafe(iso);
const row = (
  status: "running" | "completed",
  state: "active" | "waiting" | "quiet",
  progress: string,
) => ({
  id: "task",
  childThreadId: null,
  status,
  lastProgressAt: at(progress),
  activity: { state, since: at("2026-01-01T00:00:00Z") },
});

describe("delegatedTaskEvidence", () => {
  it("ignores activity once the task has settled", () => {
    expect(delegatedTaskEvidence(row("completed", "quiet", "2026-01-01T00:00:00Z"))).toBeNull();
  });

  it("prefers the quiet task when several are listed", () => {
    const fresh = delegatedTaskEvidence(row("running", "active", "2026-01-01T00:10:00Z"))!;
    const quiet = delegatedTaskEvidence(row("running", "quiet", "2026-01-01T00:01:00Z"))!;
    expect(pickDelegatedTaskEvidence([fresh, quiet])).toBe(quiet);
  });

  it("offers the presets plus an unusual saved threshold", () => {
    expect(delegatedTaskStallOptions(15)).toEqual([0, 5, 15, 30, 60]);
    expect(delegatedTaskStallOptions(null)).toEqual([0, 5, 15, 30, 60]);
    expect(delegatedTaskStallOptions(20)).toEqual([0, 5, 15, 20, 30, 60]);
    expect(delegatedTaskStallMinutes(Duration.minutes(30))).toBe(30);
  });
});
