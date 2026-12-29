import { useAtomRefresh, useAtomValue } from "@effect/atom-react";
import {
  keyedSandboxProfiles,
  presentSandboxService,
  type SandboxServiceSection,
} from "@t3tools/client-runtime/sandbox-service";
import { AuthOrchestrationReadScope } from "@t3tools/contracts/auth";
import { type EnvironmentId } from "@t3tools/contracts/baseSchemas";
import { type ExecutionEnvironmentCapabilities } from "@t3tools/contracts/environment";
import * as AsyncResult from "effect/reactivity/AsyncResult";
import * as Atom from "effect/reactivity/Atom";
import { formatMessageTimestamp } from "@t3tools/shared/messageTimestamp";
import { msg } from "gt-i18n";

import { useMessages } from "../../i18n/messages.ts";
import { sandboxEnvironment } from "../../state/sandboxes.ts";
import { useEnvironmentScope, useEnvironmentScopeDenied } from "../../state/server.ts";
import { ActionRow, TextBlock } from "./controls.tsx";

const EMPTY_QUERY = Atom.make(AsyncResult.initial<never, never>(false));

function useSandboxQuery<A, E>(atom: Atom.Atom<AsyncResult.AsyncResult<A, E>> | null) {
  const selected = atom ?? EMPTY_QUERY;
  const result = useAtomValue(selected);
  const refresh = useAtomRefresh(selected);
  return {
    data: result._tag === "Failure" ? null : AsyncResult.getOrElse(result, () => null),
    failed: result._tag === "Failure",
    pending: atom !== null && result.waiting,
    refresh,
  };
}

export function SandboxServices(props: {
  readonly environmentId: EnvironmentId;
  readonly capabilities: ExecutionEnvironmentCapabilities;
}) {
  const m = useMessages();
  const canRead = useEnvironmentScope(props.environmentId, AuthOrchestrationReadScope);
  const denied = useEnvironmentScopeDenied(props.environmentId, AuthOrchestrationReadScope);
  return canRead ? (
    <SandboxStatus {...props} />
  ) : (
    <TextBlock
      title={m(msg("Sandboxes"))}
      lines={[denied ? m(msg("Permission required")) : m(msg("Checking access…"))]}
    />
  );
}

function SandboxStatus({
  environmentId,
  capabilities,
}: {
  readonly environmentId: EnvironmentId;
  readonly capabilities: ExecutionEnvironmentCapabilities;
}) {
  const m = useMessages();
  const serviceSupported = capabilities.sandboxServiceStatus === true;
  const inventorySupported = capabilities.sandboxInventory === true;
  const input = { environmentId, input: {} };
  const statusQuery = useSandboxQuery(
    serviceSupported ? sandboxEnvironment.serviceStatus(input) : null,
  );
  const inventoryQuery = useSandboxQuery(
    !serviceSupported && inventorySupported ? sandboxEnvironment.inventory(input) : null,
  );
  const status = statusQuery.failed ? null : statusQuery.data;
  const inventory = serviceSupported ? null : inventoryQuery.data;
  const { sandboxes, workspaces } = presentSandboxService({ broker: null, inventory, status }, m);
  const query = serviceSupported ? statusQuery : inventoryQuery;
  const pending =
    (serviceSupported || inventorySupported) &&
    (query.pending || (query.data === null && !query.failed));
  return (
    <>
      <SandboxSectionBlocks
        section={sandboxes}
        {...(query.failed
          ? { status: m(msg("Details unavailable")) }
          : pending
            ? { status: m(msg("Checking…")) }
            : {})}
        warning={query.failed}
      />
      {sandboxes.setupHint !== null ? <TextBlock lines={[sandboxes.setupHint]} /> : null}
      {!serviceSupported ? (
        <TextBlock
          lines={[
            m(
              msg(
                "Connection and worker heartbeats are unverified on this server. Update it to enable connection checks.",
              ),
            ),
          ]}
        />
      ) : null}
      {query.failed ? (
        <TextBlock
          lines={[
            serviceSupported
              ? m(msg("Could not check sandbox service connections."))
              : m(msg("Could not load managed workspace inventory.")),
          ]}
          tone="danger"
        />
      ) : null}
      {(serviceSupported || inventorySupported) && sandboxes.setupHint === null ? (
        <ActionRow
          icon="arrow.clockwise"
          title={serviceSupported ? m(msg("Check connections")) : m(msg("Refresh inventory"))}
          disabled={pending}
          onPress={query.refresh}
        />
      ) : null}
      {workspaces !== null ? <SandboxSectionBlocks section={workspaces} /> : null}
      {sandboxes.setupHint === null || workspaces !== null ? (
        <TextBlock
          lines={[m(msg("Manage these in Settings, Sandboxes on the desktop or web app."))]}
        />
      ) : null}
    </>
  );
}

function SandboxSectionBlocks({
  section,
  status,
  warning = false,
}: {
  readonly section: SandboxServiceSection;
  readonly status?: string;
  readonly warning?: boolean;
}) {
  const m = useMessages();
  return (
    <>
      <TextBlock title={section.name} lines={[section.description]} />
      <TextBlock
        title={status ?? section.statusLabel}
        lines={section.issues}
        {...(warning || section.tone === "warning" ? { tone: "danger" as const } : {})}
      />
      {keyedSandboxProfiles(section.profiles).map(({ key, profile }) => (
        <TextBlock
          key={key}
          title={profile.providerLabel}
          lines={[
            profile.profile,
            m(msg`Gateway connection: ${{ connection: profile.connectionLabel }}`),
            m(msg`Worker heartbeat: ${{ heartbeat: profile.heartbeatLabel }}`),
            m(msg`Checked: ${{ checkedAt: formatMessageTimestamp(profile.checkedAt) }}`),
            ...profile.issues,
          ]}
          {...(profile.tone === "warning" ? { tone: "danger" as const } : {})}
        />
      ))}
      {section.details.map((detail) => (
        <TextBlock key={detail.label} title={detail.label} lines={[detail.value]} />
      ))}
    </>
  );
}
