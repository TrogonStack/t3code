import {
  EnvironmentId,
  ThreadId,
  ProjectId,
  type BrokerSandboxList,
  type BrokerSandboxResource,
} from "@t3tools/contracts";
import { Atom, AsyncResult } from "effect/reactivity";
import * as Effect from "effect/Effect";
import * as Cause from "effect/Cause";
import { useSyncExternalStore } from "react";
import { describe, expect, it, vi } from "vite-plus/test";
import { cdp, page, userEvent } from "vite-plus/test/browser";

import "~/index.css";
import { act, render } from "../../../test/render";
import type { EnvironmentPresentation } from "../../state/environments";
import { BrokerSandboxesSettings } from "./BrokerSandboxesSettings";

const server = vi.hoisted(() => ({
  inventory: null as BrokerSandboxList | null,
  generation: 0,
  failList: false,
  canOperate: true,
  canExec: true,
  create: vi.fn(),
  remove: vi.fn(),
  exec: vi.fn(),
  startConversation: vi.fn(),
  now: "2026-12-05T01:07",
  clockListeners: new Set<() => void>(),
}));
const environment = {
  environmentId: EnvironmentId.make("broker-controller"),
  label: "Controller",
  connection: { phase: "connected" },
  serverConfig: { environment: { capabilities: { brokerSandboxes: true } } },
} as EnvironmentPresentation;

vi.mock(import("../../hooks/useNowMinute"), () => ({
  useNowMinute: () =>
    useSyncExternalStore(
      (listener) => {
        server.clockListeners.add(listener);
        return () => server.clockListeners.delete(listener);
      },
      () => server.now,
    ),
}));
vi.mock(import("../../state/session"), async (original) => ({
  ...(await original()),
  useEnvironmentScope: () => true,
  useEnvironmentScopeDenied: () => false,
}));
vi.mock(import("../../hooks/useSettings"), async (original) => ({
  ...(await original()),
  useClientSettings: (() => "locale") as never,
}));
vi.mock(import("../../state/sandboxes"), () => {
  const resources = Atom.family((_key: string) =>
    Atom.make(
      Effect.suspend(() =>
        server.failList
          ? Effect.fail({ _tag: "InventoryTestError", message: "Broker unavailable" } as const)
          : Effect.succeed(server.inventory!),
      ),
    ),
  );
  return {
    sandboxEnvironment: {
      resources: ({ environmentId }: { environmentId: string }) =>
        resources(`${environmentId}:${server.generation}`),
      create: { label: "create", permissionAtom: () => Atom.make(server.canOperate) },
      remove: { label: "remove", permissionAtom: () => Atom.make(server.canOperate) },
      exec: { label: "exec", permissionAtom: () => Atom.make(server.canExec) },
      startConversation: {
        label: "startConversation",
        permissionAtom: () => Atom.make(server.canOperate && server.canExec),
      },
    } as never,
  };
});
vi.mock(import("../../state/use-atom-command"), async (original) => ({
  ...(await original()),
  useAtomCommand: ((command: { label: "create" | "remove" | "exec" | "startConversation" }) =>
    server[command.label]) as never,
}));

function setup(resources: ReadonlyArray<BrokerSandboxResource> = []) {
  server.generation += 1;
  server.failList = false;
  server.now = "2026-12-05T01:07";
  server.canOperate = true;
  server.canExec = true;
  server.inventory = { configured: true, resources };
  server.create.mockReset();
  server.remove.mockReset();
  server.exec.mockReset();
  server.startConversation.mockReset();
  server.startConversation.mockResolvedValue(
    AsyncResult.success({
      threadId: ThreadId.make("sandbox-conversation"),
      projectId: ProjectId.make("sandbox-control"),
    }),
  );
  server.create.mockImplementation(async ({ input }) => {
    const resource = { ...running, name: input.name };
    server.inventory = { configured: true, resources: [resource] };
    return AsyncResult.success(resource);
  });
  server.exec.mockResolvedValue(
    AsyncResult.success({ stdout: "hello\n", stderr: "", exitCode: 0, truncated: false }),
  );
  server.remove.mockImplementation(async () => {
    const resource = { ...running, state: "stopped" as const };
    server.inventory = { configured: true, resources: [resource] };
    return AsyncResult.success(resource);
  });
}
const running = {
  id: "owned-resource",
  name: "review-sandbox",
  provider: "e2b",
  leaseId: "broker-lease",
  state: "running",
  deadlineMs: 1922788800000,
  createdAtMs: 1796400000000,
  observedAtMs: 1796400001000,
} as BrokerSandboxResource;

describe("Broker sandbox controls", () => {
  it("retries a conversation start with the same request and opens its normal thread route", async () => {
    setup([running]);
    server.inventory = { ...server.inventory!, conversationConfigured: true };
    server.startConversation.mockResolvedValueOnce(
      AsyncResult.failure(Cause.fail(new Error("Bridge unavailable"))),
    );
    await using screen = await render(<BrokerSandboxesSettings environment={environment} />);
    const start = screen.getByRole("button", { name: "Start conversation", exact: true });
    await userEvent.click(start);
    await expect.element(screen.getByRole("alert")).toHaveTextContent("Bridge unavailable");
    await userEvent.click(start);
    await vi.waitFor(() =>
      expect(screen.router?.state.location.pathname).toBe(
        "/broker-controller/sandbox-conversation",
      ),
    );
    expect(server.startConversation).toHaveBeenCalledTimes(2);
    const request = server.startConversation.mock.calls[0]?.[0];
    expect(request).toEqual({
      environmentId: environment.environmentId,
      input: { id: running.id, requestId: expect.any(String) },
    });
    expect(server.startConversation.mock.calls[1]?.[0]).toEqual(request);
  });

  it.each([
    { canOperate: false, canExec: true, configured: true },
    { canOperate: true, canExec: false, configured: true },
    { canOperate: true, canExec: true, configured: false },
  ])("gates conversation creation on configuration and both grants: %j", async (access) => {
    setup([running]);
    server.canOperate = access.canOperate;
    server.canExec = access.canExec;
    server.inventory = { ...server.inventory!, conversationConfigured: access.configured };
    await using screen = await render(<BrokerSandboxesSettings environment={environment} />);
    await expect.element(screen.getByText(running.name, { exact: true })).toBeVisible();
    await expect
      .element(screen.getByRole("button", { name: "Start conversation" }))
      .not.toBeInTheDocument();
    expect(server.startConversation).not.toHaveBeenCalled();
  });

  it.each([
    { state: "running" as const, deadlineMs: Date.parse("2026-12-05T01:00:00Z") },
    { state: "stopped" as const, deadlineMs: running.deadlineMs },
  ])("opens retained conversation history for a read-only $state sandbox", async (status) => {
    setup([{ ...running, ...status, boundThreadId: ThreadId.make("retained-history") }]);
    server.canOperate = false;
    server.canExec = false;
    await using screen = await render(<BrokerSandboxesSettings environment={environment} />);
    const open = screen.getByRole("link", { name: "Open conversation" });
    await expect.element(open).toHaveAttribute("href", "/broker-controller/retained-history");
    await userEvent.click(open);
    await vi.waitFor(() =>
      expect(screen.router?.state.location.pathname).toBe("/broker-controller/retained-history"),
    );
    expect(server.startConversation).not.toHaveBeenCalled();
  });

  it.each([
    { state: "running" as const, deadlineMs: Date.parse("2026-12-05T01:00:00Z") },
    { state: "stopped" as const, deadlineMs: running.deadlineMs },
  ])("disables new conversations for an unusable $state sandbox", async (status) => {
    setup([{ ...running, ...status }]);
    server.inventory = { ...server.inventory!, conversationConfigured: true };
    await using screen = await render(<BrokerSandboxesSettings environment={environment} />);
    await expect.element(screen.getByRole("button", { name: "Start conversation" })).toBeDisabled();
    expect(server.startConversation).not.toHaveBeenCalled();
  });

  it("retains bound conversation history and shows refusal while its turn is active", async () => {
    setup([{ ...running, boundThreadId: ThreadId.make("retained-history") }]);
    server.remove.mockResolvedValueOnce(
      AsyncResult.failure(
        Cause.fail(new Error("Stop the active conversation turn before deleting this sandbox.")),
      ),
    );
    await using screen = await render(<BrokerSandboxesSettings environment={environment} />);
    await userEvent.click(screen.getByRole("button", { name: "Delete", exact: true }));
    const deletion = page.getByRole("alertdialog", { name: "Delete sandbox?" });
    await expect
      .element(
        deletion.getByText(
          "Conversation history is kept. Stop any active turn before deleting the sandbox.",
        ),
      )
      .toBeVisible();
    await userEvent.click(deletion.getByRole("button", { name: "Delete sandbox", exact: true }));
    await expect
      .element(deletion.getByRole("alert"))
      .toHaveTextContent("Stop the active conversation turn before deleting this sandbox.");
    await expect.element(deletion).toBeVisible();
    await userEvent.click(deletion.getByRole("button", { name: "Cancel" }));
    await expect
      .element(screen.getByRole("link", { name: "Open conversation" }))
      .toBeInTheDocument();
  });

  it("creates a resource, runs a bounded command and waits for deletion confirmation", async () => {
    setup();
    await using screen = await render(<BrokerSandboxesSettings environment={environment} />);
    await expect.element(screen.getByText("No E2B sandboxes yet")).toBeVisible();
    await userEvent.click(screen.getByRole("button", { name: "Create sandbox" }));
    const create = page.getByRole("dialog", { name: "Create E2B sandbox" });
    await userEvent.fill(
      create.getByRole("textbox", { name: "Name", exact: true }),
      "review-sandbox",
    );
    await userEvent.click(create.getByRole("button", { name: "Create sandbox" }));
    await expect.element(create).not.toBeInTheDocument();
    expect(server.create).toHaveBeenCalledWith({
      environmentId: environment.environmentId,
      input: { requestId: expect.any(String), name: "review-sandbox", timeoutMs: 900_000 },
    });
    await userEvent.click(screen.getByRole("button", { name: "Refresh" }));
    await expect.element(screen.getByText("review-sandbox", { exact: true })).toBeVisible();
    await userEvent.click(screen.getByRole("button", { name: "Run command" }));
    const command = page.getByRole("dialog", { name: "Run command in review-sandbox" });
    await userEvent.fill(
      command.getByRole("textbox", { name: "Command", exact: true }),
      "printf hello",
    );
    await userEvent.click(command.getByRole("button", { name: "Run command" }));
    await expect.element(command.getByText("hello", { exact: true })).toBeVisible();
    expect(server.exec).toHaveBeenCalledWith({
      environmentId: environment.environmentId,
      input: { id: running.id, command: "printf hello" },
    });
    await userEvent.click(command.getByRole("button", { name: "Close", exact: true }).last());
    await userEvent.click(screen.getByRole("button", { name: "Delete", exact: true }));
    const deletion = page.getByRole("alertdialog", { name: "Delete sandbox?" });
    expect(server.remove).not.toHaveBeenCalled();
    await userEvent.click(deletion.getByRole("button", { name: "Cancel" }));
    expect(server.remove).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole("button", { name: "Delete", exact: true }));
    await userEvent.click(deletion.getByRole("button", { name: "Delete sandbox", exact: true }));
    await expect.element(deletion).not.toBeInTheDocument();
    expect(server.remove).toHaveBeenCalledWith({
      environmentId: environment.environmentId,
      input: { id: running.id },
    });
    await userEvent.click(screen.getByRole("button", { name: "Refresh" }));
    await expect.element(screen.getByText("Stopped", { exact: true })).toBeVisible();
  });

  it.each([
    { canOperate: false, canExec: false },
    { canOperate: false, canExec: true },
    { canOperate: true, canExec: false },
  ])("honors resource and terminal grants separately: %j", async ({ canOperate, canExec }) => {
    setup([running]);
    server.canOperate = canOperate;
    server.canExec = canExec;
    await using screen = await render(<BrokerSandboxesSettings environment={environment} />);
    await expect.element(screen.getByText("review-sandbox", { exact: true })).toBeVisible();
    const create = screen.getByRole("button", { name: "Create sandbox" });
    const remove = screen.getByRole("button", { name: "Delete", exact: true });
    const exec = screen.getByRole("button", { name: "Run command" });
    if (canOperate) {
      await expect.element(create).toBeVisible();
      await expect.element(remove).toBeVisible();
    } else {
      await expect.element(create).not.toBeInTheDocument();
      await expect.element(remove).not.toBeInTheDocument();
    }
    if (canExec) await expect.element(exec).toBeVisible();
    else await expect.element(exec).not.toBeInTheDocument();
  });

  it("hides stale running status when refreshing inventory fails", async () => {
    setup([running]);
    await using screen = await render(<BrokerSandboxesSettings environment={environment} />);
    await expect.element(screen.getByText("Running", { exact: true })).toBeVisible();
    server.failList = true;
    await userEvent.click(screen.getByRole("button", { name: "Refresh" }));
    await expect.element(screen.getByText("Could not load sandboxes")).toBeVisible();
    await expect.element(screen.getByText("Running", { exact: true })).not.toBeInTheDocument();
  });

  it("keeps a near-term UTC lease executable in a non-UTC browser and labels real expiry", async () => {
    await cdp().send("Emulation.setTimezoneOverride", { timezoneId: "America/New_York" });
    await using _timezone = {
      [Symbol.asyncDispose]: async () => {
        await cdp().send("Emulation.setTimezoneOverride", { timezoneId: "" });
      },
    };
    expect(new Date("2026-12-05T01:07:00Z").getTimezoneOffset()).toBe(300);
    setup([
      {
        ...running,
        deadlineMs: Date.parse("2026-12-05T01:16:35Z"),
        observedAtMs: Date.parse("2026-12-05T01:07:00Z"),
      },
    ]);
    await using screen = await render(<BrokerSandboxesSettings environment={environment} />);
    await expect.element(screen.getByText("review-sandbox", { exact: true })).toBeVisible();
    const run = screen.getByRole("button", { name: "Run command", exact: true });
    expect(run.element()).toBeEnabled();
    await userEvent.click(run);
    const command = page.getByRole("dialog", { name: "Run command in review-sandbox" });
    await userEvent.click(command.getByRole("button", { name: "Run command", exact: true }));
    await expect.element(command.getByText("hello", { exact: true })).toBeVisible();
    expect(server.exec).toHaveBeenCalledWith({
      environmentId: environment.environmentId,
      input: { id: running.id, command: "uname -a" },
    });
    await userEvent.click(command.getByRole("button", { name: "Close", exact: true }).last());
    await act(() => {
      server.now = "2026-12-05T01:17";
      for (const listener of server.clockListeners) listener();
    });
    await expect.element(run).toBeDisabled();
    await expect.element(screen.getByText("Lease deadline passed", { exact: true })).toBeVisible();
    await expect.element(screen.getByText("Running", { exact: true })).not.toBeInTheDocument();
  });
});
