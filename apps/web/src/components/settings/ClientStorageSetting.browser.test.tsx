import { expect, it, vi } from "vite-plus/test";
import { page } from "vite-plus/test/browser";
import "~/index.css";
import { render, stubGlobal } from "../../../test/render";
import { setPrivateClientStatus } from "../../privateClientState";
import { ClientStorageSetting } from "./ClientStorageSetting";

it("confirms memory-only storage and server drafts with one restart", async () => {
  const setClientStorage = vi.fn(async () => undefined);
  using _bridge = stubGlobal("desktopBridge", {
    getLocalEnvironmentEnabled: () => false,
    getLocalEnvironmentBootstraps: () => [],
    getClientStorage: () => ({ mode: "persistent", managed: false }),
    setClientStorage,
  });
  await using screen = await render(<ClientStorageSetting />);
  await screen.getByRole("switch", { name: "Memory-only client storage" }).click();
  expect(setClientStorage).not.toHaveBeenCalled();
  await expect.element(page.getByText(/drafts save on the server/)).toBeVisible();
  await page.getByRole("button", { name: "Cancel", exact: true }).click();
  expect(setClientStorage).not.toHaveBeenCalled();
  await screen.getByRole("switch", { name: "Memory-only client storage" }).click();
  await page.getByRole("button", { name: "Restart and apply" }).click();
  expect(setClientStorage).toHaveBeenCalledExactlyOnceWith("memory");
});

it("keeps unsaved server drafts in the current client instead of restarting", async () => {
  const setClientStorage = vi.fn(async () => undefined);
  using _bridge = stubGlobal("desktopBridge", {
    getLocalEnvironmentEnabled: () => false,
    getLocalEnvironmentBootstraps: () => [],
    getClientStorage: () => ({ mode: "memory", managed: false }),
    setClientStorage,
  });
  using _status = { [Symbol.dispose]: () => setPrivateClientStatus({ dirty: false }) };
  setPrivateClientStatus({ dirty: true });
  await using screen = await render(<ClientStorageSetting />);
  await screen.getByRole("switch", { name: "Memory-only client storage" }).click();
  await page.getByRole("button", { name: "Restart and apply" }).click();
  await expect.element(page.getByText(/Drafts are not saved yet/)).toBeVisible();
  expect(setClientStorage).not.toHaveBeenCalled();
  await page.getByRole("button", { name: "Cancel", exact: true }).click();
});

it("shows the managed mode without offering a change", async () => {
  using _bridge = stubGlobal("desktopBridge", {
    getLocalEnvironmentEnabled: () => false,
    getLocalEnvironmentBootstraps: () => [],
    getClientStorage: () => ({ mode: "memory", managed: true }),
    setClientStorage: vi.fn(),
  });
  await using screen = await render(<ClientStorageSetting />);
  await expect
    .element(screen.getByRole("switch", { name: "Memory-only client storage" }))
    .toBeChecked();
  await expect
    .element(screen.getByRole("switch", { name: "Memory-only client storage" }))
    .toBeDisabled();
});
