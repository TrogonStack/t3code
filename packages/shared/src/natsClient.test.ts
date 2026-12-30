import { expect, it } from "vite-plus/test";

import { forgetNatsRoute, registerNatsRoute, setSavedNatsRoutes } from "./natsClient.ts";
import { withNatsFetch } from "./natsFetch.ts";
import { natsRouteBaseUrl, type NatsRoute } from "./natsRoute.ts";

// Nothing listens there, so a known route fails to connect and an unknown one is refused by name.
const route: NatsRoute = {
  server: "ws://127.0.0.1:1",
  environmentId: "env-1",
  auth: { type: "none" },
  hostKey: "A".repeat(43),
};
const fetch = withNatsFetch(() => Promise.reject(new Error("left the tunnel")));
const failure = (address = natsRouteBaseUrl(route)) =>
  fetch(address).then(
    () => "answered",
    (cause: unknown) => String(cause),
  );

it("uses a saved route only while it is saved", async () => {
  expect(await failure()).toContain("not set up");
  let saved = [route];
  setSavedNatsRoutes(() => saved);
  expect(await failure()).not.toContain("not set up");
  saved = [];
  expect(await failure()).toContain("not set up");
  expect(await failure()).not.toContain("left the tunnel");
});

it("keeps a route being paired apart from the saved one it claims to be", async () => {
  setSavedNatsRoutes(() => []);
  const address = registerNatsRoute(route);
  expect(address).not.toBe(natsRouteBaseUrl(route));
  expect(await failure(address)).not.toContain("not set up");
  expect(await failure()).toContain("not set up");
  forgetNatsRoute(address);
  expect(await failure(address)).toContain("not set up");
});
