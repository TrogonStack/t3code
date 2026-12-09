import { afterEach, expect, it, vi } from "vite-plus/test";

const fixture = vi.hoisted(() => ({
  save: vi.fn(async (_content: string) => undefined),
  status: { hydrated: true, phase: "ready", dirty: false, message: "" },
}));

vi.mock("./privateClientState", () => ({
  isPrivateClient: true,
  getPrivateClientStatus: () => fixture.status,
  setPrivateClientStatus: (patch: Partial<typeof fixture.status>) => {
    Object.assign(fixture.status, patch);
  },
  settledPrivateClientStatus: () => ({ phase: "ready", message: "" }),
}));
vi.mock("./privateClientDrafts", () => ({
  readPrivateClientDrafts: async () => null,
  savePrivateClientDrafts: fixture.save,
}));

import { useComposerDraftStore } from "./composerDraftStore";

afterEach(() => vi.useRealTimers());

it("sends a private draft through the actual debounced persistence adapter", async () => {
  await useComposerDraftStore.persist.rehydrate();
  vi.useFakeTimers();
  fixture.save.mockClear();
  useComposerDraftStore.setState({});
  expect(fixture.status.phase).toBe("saving");
  await vi.advanceTimersByTimeAsync(350);
  expect(fixture.save).toHaveBeenCalledTimes(1);
  expect(JSON.parse(fixture.save.mock.calls[0]![0]).state).toHaveProperty("draftsByThreadKey");
  expect(fixture.status.phase).toBe("ready");
  expect(fixture.status.dirty).toBe(false);
});
