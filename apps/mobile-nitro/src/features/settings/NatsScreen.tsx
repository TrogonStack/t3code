import { useAtomValue } from "@effect/atom-react";
import {
  NATS_SIGN_IN_METHODS,
  natsBrokerUrl,
  natsConnectionProblem,
  natsEncryptionDescription,
  natsSecretLabel,
  natsSignInMethodLabel,
  natsSubjectPrefixProblem,
  type NatsParty,
  presentNatsStatus,
} from "@t3tools/client-runtime/nats-settings";
import {
  isBlankSecretDraft,
  type SecretRequestSource,
  type SecretSettingDraft,
  secretSettingDraft,
  secretSettingDraftValue,
  settingSecretSources,
} from "@t3tools/client-runtime/secret-request";
import {
  isAtomCommandInterrupted,
  runAtomCommand,
  squashAtomCommandFailure,
} from "@t3tools/client-runtime/state/runtime";
import { errorDisplayMessage } from "@t3tools/client-runtime/errors";
import {
  AuthAccessReadScope,
  AuthAccessWriteScope,
  AuthProvidersManageScope,
} from "@t3tools/contracts/auth";
import type { EnvironmentId } from "@t3tools/contracts/baseSchemas";
import type { NatsConnectionSettings, NatsSettings, NatsStatus } from "@t3tools/contracts/nats";
import { isSecretReference } from "@t3tools/contracts/settingsSecretValue";
import { msg } from "gt-i18n";
import { type StackNavigationProp, useNavigation, useRoute } from "nitro-ui-navigation";
import { View } from "nitro-ui-renderer";
import * as AsyncResult from "effect/reactivity/AsyncResult";
import { useState } from "react";

import { m as mNow, type MessageResolver, useMessages } from "../../i18n/messages.ts";
import type { SettingsRoutes } from "../../routes.ts";
import { useOptionalAtomValue } from "../../state/optionalAtom.ts";
import { appAtomRegistry } from "../../state/registry.ts";
import { serverEnvironment, useEnvironmentScope } from "../../state/server.ts";
import { GroupedRow, GroupedSection } from "../../ui/Grouped.tsx";
import { MenuOverlay } from "../../ui/MenuButton.tsx";
import { NavigationBar } from "../../ui/NavigationBar.tsx";
import { dismissKeyboard } from "../../ui/uikit.ts";
import { FieldRow, Note, SettingsPage, TextBlock, ToggleRow, ValueRow } from "./controls.tsx";

/** `status` is null until the server answers, and stays so where it has no NATS to report. */
function useNats(environmentId: EnvironmentId) {
  const config = useAtomValue(serverEnvironment.configValueAtom(environmentId));
  const canRead = useEnvironmentScope(environmentId, AuthAccessReadScope);
  const settings = config?.settings.nats;
  const result = useOptionalAtomValue(
    settings !== undefined && canRead
      ? serverEnvironment.natsStatusLive({ environmentId, input: {} })
      : null,
  );
  const unavailable =
    config !== null && (settings === undefined || !canRead || result?._tag === "Failure");
  const status = result === null || unavailable ? null : AsyncResult.getOrElse(result, () => null);
  return { config, settings, status, unavailable };
}

/** The way into an environment's NATS settings; nothing where it has none. */
export function NatsSection(props: {
  readonly environmentId: EnvironmentId;
  /** Tells the rows apart when several environments are listed. */
  readonly environmentLabel?: string;
}) {
  const m = useMessages();
  const navigation = useNavigation<StackNavigationProp<SettingsRoutes>>();
  const { environmentId, environmentLabel } = props;
  const { status } = useNats(environmentId);
  if (status === null) return null;
  const { label } = presentNatsStatus(status, m);
  return (
    <GroupedSection>
      <GroupedRow
        icon="point.3.connected.trianglepath.dotted"
        title="NATS"
        subtitle={[environmentLabel, label].filter(Boolean).join(" · ")}
        chevron
        onPress={() => navigation.push("Nats", { environmentId })}
      />
    </GroupedSection>
  );
}

export function NatsScreen() {
  const m = useMessages();
  const { environmentId } = useRoute().params as SettingsRoutes["Nats"];
  const { config, settings, status, unavailable } = useNats(environmentId);
  if (config === null || settings === undefined || status === null) {
    return (
      <View layout={{ flex: 1 }}>
        <NavigationBar itemStyle="standard" title={{ text: "NATS" }} />
        <SettingsPage>
          <Note>
            {unavailable
              ? m(msg("NATS settings are not available on this environment."))
              : m(msg("Loading…"))}
          </Note>
        </SettingsPage>
      </View>
    );
  }
  return (
    <NatsForm
      key={environmentId}
      environmentId={environmentId}
      config={config}
      settings={settings}
      status={status}
    />
  );
}

interface PartyDraft {
  readonly url: string;
  readonly method: NatsConnectionSettings["method"];
  readonly user: string;
  readonly secret: SecretSettingDraft;
}

const partyDraft = (saved: NatsConnectionSettings): PartyDraft => ({
  url: saved.url,
  method: saved.method,
  user: saved.user,
  secret: secretSettingDraft(saved.secret),
});

/**
 * What the draft would save. `patch` leaves the secret out to keep the saved one, which the client
 * only holds redacted and which belongs to the URL and sign-in method it was saved with.
 */
function settleParty(
  draft: PartyDraft,
  saved: NatsConnectionSettings,
  sources: ReadonlyArray<SecretRequestSource>,
  sameBroker: boolean,
) {
  const base = { url: draft.url.trim(), method: draft.method, user: draft.user.trim() };
  const withSecret = (secret: NatsConnectionSettings["secret"], invalid: string | null = null) => ({
    connection: { ...base, secret },
    patch: { ...base, secret },
    invalid,
  });
  if (draft.method === "none") return withSecret("");
  const unchanged =
    draft.method === saved.method &&
    sameBroker &&
    (isSecretReference(saved.secret)
      ? draft.secret.sourceId === saved.secret.provider &&
        draft.secret.text.trim() === saved.secret.reference
      : isBlankSecretDraft(draft.secret));
  if (unchanged) {
    return { connection: { ...base, secret: saved.secret }, patch: base, invalid: null };
  }
  if (isBlankSecretDraft(draft.secret)) return withSecret("");
  const value = secretSettingDraftValue(draft.secret, sources);
  if (value === undefined) {
    const source = sources.find(({ id }) => id === draft.secret.sourceId);
    return withSecret("", source?.invalidReferenceMessage ?? null);
  }
  return withSecret(typeof value === "string" ? value.trim() : value);
}

function NatsForm(props: {
  readonly environmentId: EnvironmentId;
  readonly config: NonNullable<ReturnType<typeof useNats>["config"]>;
  readonly settings: NatsSettings;
  readonly status: NatsStatus;
}) {
  const m = useMessages();
  const { environmentId, config, settings, status } = props;
  const canWrite = useEnvironmentScope(environmentId, AuthAccessWriteScope);
  const canUseReferences = useEnvironmentScope(environmentId, AuthProvidersManageScope);
  const [enabledDraft, setEnabled] = useState<boolean | null>(null);
  const [encryptionDraft, setEncryption] = useState<boolean | null>(null);
  const [host, setHost] = useState(() => partyDraft(settings.host));
  const [device, setDevice] = useState(() => partyDraft(settings.device));
  const [subjectPrefix, setSubjectPrefix] = useState(settings.subjectPrefix);
  // Remounts the uncontrolled secret fields once what was typed is saved.
  const [saves, setSaves] = useState(0);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const fromEnvironment = status.source === "environment";
  const locked = !canWrite || fromEnvironment || saving;
  const sourcesFor = (saved: NatsConnectionSettings) =>
    settingSecretSources(canUseReferences ? config : null, saved.secret, m);
  const hostSources = sourcesFor(settings.host);
  const deviceSources = sourcesFor(settings.device);
  const sameBroker = (party: NatsParty) =>
    natsBrokerUrl((party === "host" ? host : device).url, host.url) ===
    natsBrokerUrl(settings[party].url, settings.host.url);
  const hostSettled = settleParty(host, settings.host, hostSources, sameBroker("host"));
  const deviceSettled = settleParty(device, settings.device, deviceSources, sameBroker("device"));
  const problemOf = (party: NatsParty, settled: typeof hostSettled) =>
    settled.invalid ??
    natsConnectionProblem(party, settled.connection, hostSettled.connection.url, m);
  const hostProblem = problemOf("host", hostSettled);
  const deviceProblem = problemOf("device", deviceSettled);
  const ready = hostProblem === null && deviceProblem === null;
  const enabled = enabledDraft ?? settings.enabled;
  const encryption = encryptionDraft ?? settings.encryption;
  const prefixProblem = natsSubjectPrefixProblem(subjectPrefix, m);
  const blocked =
    prefixProblem !== null ||
    (enabled ? !ready : hostSettled.invalid !== null || deviceSettled.invalid !== null);

  const save = async () => {
    if (locked || blocked) return;
    dismissKeyboard();
    setSaving(true);
    setError(null);
    const result = await runAtomCommand(
      appAtomRegistry,
      serverEnvironment.updateSettings,
      {
        environmentId,
        input: {
          patch: {
            nats: {
              // Only what was changed here, or an old value could undo a change made elsewhere.
              ...(enabledDraft === null ? {} : { enabled }),
              ...(encryptionDraft === null ? {} : { encryption }),
              subjectPrefix: subjectPrefix.trim(),
              host: hostSettled.patch,
              device: deviceSettled.patch,
            },
          },
        },
      },
      { reportFailure: false },
    );
    setSaving(false);
    if (result._tag === "Success") {
      const saved = (draft: PartyDraft) =>
        draft.secret.sourceId === null ? { ...draft, secret: { sourceId: null, text: "" } } : draft;
      setHost(saved);
      setDevice(saved);
      setEnabled(null);
      setEncryption(null);
      setSaves((count) => count + 1);
    } else if (!isAtomCommandInterrupted(result)) {
      setError(
        errorDisplayMessage(squashAtomCommandFailure(result), mNow) ??
          mNow(msg("The action could not be completed. Try again.")),
      );
    }
  };

  const presented = presentNatsStatus(status, m);
  return (
    <View layout={{ flex: 1 }}>
      <NavigationBar
        itemStyle="standard"
        title={{ text: "NATS" }}
        {...(!canWrite || fromEnvironment
          ? {}
          : {
              confirm: {
                label: m(msg("Save")),
                disabled: blocked,
                busyLabel: saving ? m(msg("Saving…")) : undefined,
                onPress: () => void save(),
              },
            })}
      />
      <SettingsPage lazy>
        <GroupedSection
          key="status"
          problem={error ?? undefined}
          {...(fromEnvironment
            ? {
                footer: m(
                  msg`The ${{ variable: "T3CODE_NATS_URL" }} environment variables are in use, so these settings are read-only.`,
                ),
              }
            : !canWrite
              ? { footer: m(msg("This connection does not have permission to change NATS.")) }
              : !ready
                ? { footer: m(msg("Complete both connections to turn NATS on.")) }
                : {})}
        >
          <ToggleRow
            title={m(msg("Connect through NATS"))}
            value={fromEnvironment ? status.state !== "off" : enabled}
            disabled={locked || (!enabled && !ready)}
            onChange={setEnabled}
          />
          <TextBlock
            title={presented.label}
            lines={[status.broker, presented.detail]}
            {...(presented.tone === "warning" ? { tone: "danger" as const } : {})}
          />
        </GroupedSection>
        <PartySection
          key="host"
          m={m}
          title={m(msg("This server's connection"))}
          draft={host}
          saved={settings.host}
          sources={hostSources}
          problem={hostProblem}
          urlPlaceholder="tls://nats.example.com:4222"
          disabled={locked}
          saves={saves}
          sameBroker={sameBroker("host")}
          onChange={setHost}
        />
        <PartySection
          key="device"
          m={m}
          title={m(msg("Devices' connection"))}
          note={m(
            msg("Pairing links give devices this sign-in, so use a separate NATS user for it."),
          )}
          draft={device}
          saved={settings.device}
          sources={deviceSources}
          problem={deviceProblem}
          urlPlaceholder="wss://nats.example.com"
          disabled={locked}
          saves={saves}
          sameBroker={sameBroker("device")}
          onChange={setDevice}
        />
        {fromEnvironment ? null : (
          <GroupedSection key="encryption" footer={natsEncryptionDescription(m)}>
            <ToggleRow
              title={m(msg("Encrypt traffic"))}
              value={encryption}
              disabled={locked}
              onChange={setEncryption}
            />
          </GroupedSection>
        )}
        <GroupedSection
          key="prefix"
          title={m(msg("Subject prefix"))}
          footer={m(
            msg(
              "Optional. Every NATS subject starts with it, such as acme.prod. After a change, pair devices that use NATS again.",
            ),
          )}
          {...(prefixProblem === null ? {} : { problem: prefixProblem })}
        >
          <FieldRow
            label={m(msg("Subject prefix"))}
            placeholder="acme.prod"
            defaultValue={subjectPrefix}
            verbatim
            disabled={locked}
            onChange={setSubjectPrefix}
          />
        </GroupedSection>
      </SettingsPage>
    </View>
  );
}

function PartySection(props: {
  readonly m: MessageResolver;
  readonly title: string;
  readonly note?: string;
  readonly draft: PartyDraft;
  readonly saved: NatsConnectionSettings;
  readonly sources: ReadonlyArray<SecretRequestSource>;
  readonly problem: string | null;
  readonly urlPlaceholder: string;
  readonly disabled: boolean;
  readonly saves: number;
  readonly sameBroker: boolean;
  readonly onChange: (draft: PartyDraft) => void;
}) {
  const { m, title, draft, saved, sources, disabled } = props;
  const change = (patch: Partial<PartyDraft>) => props.onChange({ ...draft, ...patch });
  const source = sources.find(({ id }) => id === draft.secret.sourceId);
  const secretLabel = natsSecretLabel(draft.method, m);
  const typed = draft.secret.sourceId === null;
  // A .creds file is several lines, which the masked one-line field cannot take.
  const creds = typed && draft.method === "creds";
  const stored =
    typed &&
    draft.method === saved.method &&
    props.sameBroker &&
    typeof saved.secret === "string" &&
    saved.secret !== "";
  const valueLabel = m(msg({ context: "enter the secret value directly" })`Value`);
  const pickSource = (id: string) => {
    const sourceId = sources.find((candidate) => candidate.id === id)?.id ?? null;
    if (sourceId !== draft.secret.sourceId) change({ secret: { sourceId, text: "" } });
  };
  const footer = [props.note, props.problem].filter(Boolean).join(" ");
  return (
    <GroupedSection title={title} separated {...(footer === "" ? {} : { footer })}>
      <FieldRow
        key="url"
        label="URL"
        placeholder={props.urlPlaceholder}
        defaultValue={draft.url}
        verbatim
        disabled={disabled}
        onChange={(url) => change({ url })}
      />
      <ValueRow
        key="method"
        label={m(msg("Sign in with"))}
        value={natsSignInMethodLabel(draft.method, m)}
        chevron="down"
        disabled={disabled}
        menu={
          <MenuOverlay
            accessibilityTitle={m(msg("Sign in with"))}
            items={NATS_SIGN_IN_METHODS.map((method) => ({
              id: method,
              title: natsSignInMethodLabel(method, m),
              group: "",
              on: method === draft.method,
            }))}
            onSelect={(id) => {
              const method = NATS_SIGN_IN_METHODS.find((candidate) => candidate === id);
              if (method === undefined || method === draft.method) return;
              change({
                method,
                secret: secretSettingDraft(method === saved.method ? saved.secret : ""),
              });
            }}
          />
        }
      />
      {draft.method === "password" ? (
        <FieldRow
          key="user"
          label={m(msg("User"))}
          defaultValue={draft.user}
          verbatim
          disabled={disabled}
          onChange={(user) => change({ user })}
        />
      ) : null}
      {secretLabel === null || sources.length === 0 ? null : (
        <ValueRow
          key="source"
          label={m(msg({ context: "where a secret value comes from" })`Source`)}
          value={source?.label ?? valueLabel}
          chevron="down"
          disabled={disabled}
          menu={
            <MenuOverlay
              accessibilityTitle={m(msg({ context: "where a secret value comes from" })`Source`)}
              items={[{ id: "", label: valueLabel }, ...sources].map(({ id, label }) => ({
                id,
                title: label,
                group: "",
                on: id === (draft.secret.sourceId ?? ""),
              }))}
              onSelect={pickSource}
            />
          }
        />
      )}
      {secretLabel === null ? null : (
        <FieldRow
          key={`secret:${draft.method}:${draft.secret.sourceId ?? ""}:${props.saves}`}
          {...(creds
            ? { multiline: true, placeholder: secretLabel }
            : {
                label: typed
                  ? secretLabel
                  : m(msg({ context: "points at a value in a secret provider" })`Reference`),
                ...(source === undefined ? {} : { placeholder: source.referencePlaceholder }),
              })}
          defaultValue={draft.secret.text}
          verbatim
          secret={typed && !creds}
          stored={stored}
          disabled={disabled}
          onChange={(text) => change({ secret: { sourceId: draft.secret.sourceId, text } })}
        />
      )}
    </GroupedSection>
  );
}
