import { createFileRoute } from "@tanstack/react-router";
import { lazy, Suspense } from "react";
import { SandboxesSettings } from "../components/settings/SandboxesSettings";
import type { SandboxDemoScenario } from "../components/settings/SandboxesDemo";

const SandboxesDemo = lazy(() => import("../components/settings/SandboxesDemo"));

function SettingsSandboxesRoute() {
  const { demo } = Route.useSearch();
  return import.meta.env.DEV && demo !== undefined ? (
    <Suspense fallback={null}>
      <SandboxesDemo key={demo} initialScenario={demo} />
    </Suspense>
  ) : (
    <SandboxesSettings />
  );
}

export const Route = createFileRoute("/_chat/settings/sandboxes")({
  validateSearch: (search): { demo?: SandboxDemoScenario } => {
    if (!import.meta.env.DEV) return {};
    switch (search.demo) {
      case "ready":
      case "creating":
      case "expired":
      case "stopping":
      case "empty":
      case "configuration-error":
      case "permission-denied":
      case "offline":
        return { demo: search.demo };
      default:
        return {};
    }
  },
  component: SettingsSandboxesRoute,
});
