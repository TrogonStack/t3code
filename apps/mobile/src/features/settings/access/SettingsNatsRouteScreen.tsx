import { useAtomValue } from "@effect/atom-react";
import { useNavigation, usePreventRemove, type StaticScreenProps } from "@react-navigation/native";
import { errorDisplayMessage } from "@t3tools/client-runtime/errors";
import {
  NATS_SIGN_IN_METHODS,
  natsBrokerUrl,
  natsConnectionProblem,
  natsEncryptionDescription,
  natsSecretLabel,
  natsSignInMethodLabel,
  natsSubjectPrefixProblem,
  presentNatsStatus,
  type NatsParty,
} from "@t3tools/client-runtime/nats-settings";
import {
  isBlankSecretDraft,
  secretForUrl,
  secretSettingDraft,
  secretSettingDraftValue,
  settingSecretSources,
  type SecretSettingDraft,
} from "@t3tools/client-runtime/secret-request";
import {
  isAtomCommandInterrupted,
  squashAtomCommandFailure,
} from "@t3tools/client-runtime/state/runtime";
import { AuthAccessWriteScope, AuthProvidersManageScope } from "@t3tools/contracts/auth";
import type { EnvironmentId } from "@t3tools/contracts/baseSchemas";
import type { NatsConnectionSettings, NatsSettings, NatsStatus } from "@t3tools/contracts/nats";
import type { ServerConfig } from "@t3tools/contracts/server";
import { isSecretReference } from "@t3tools/contracts/settingsSecretValue";
import { msg, useGT, useMessages } from "gt-react-native";
import { useState } from "react";
import { Keyboard } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";

import { AppText as Text } from "../../../components/ui/AppText";
import * as Dialog from "../../../components/ui/Dialog";
import { ListInputRow } from "../../../components/ui/ListInputRow";
import { ListToggleRow } from "../../../components/ui/ListToggleRow";
import { ScreenScrollView } from "../../../components/ui/ScreenScrollView";
import { useEnvironmentPresentation } from "../../../state/presentation";
import { useEnvironmentQuery } from "../../../state/query";
import { serverEnvironment } from "../../../state/server";
import { useEnvironmentScope } from "../../../state/session";
import { useAtomCommand } from "../../../state/use-atom-command";
import { SettingsScreen } from "../components/SettingsScreen";
import { SettingsSection } from "../components/SettingsSection";
import { SettingsSelectRow } from "../components/SettingsSelectRow";

export function SettingsNatsRouteScreen({
  route,
}: StaticScreenProps<{ readonly environmentId: EnvironmentId }>) {
  return (
    <NatsSettingsPage key={route.params.environmentId} environmentId={route.params.environmentId} />
  );
}

/** Only what was changed here; everything else follows the server. */
interface ConnectionEdits {
  readonly url?: string;
  readonly method?: NatsConnectionSettings["method"];
  readonly user?: string;
  readonly secret?: SecretSettingDraft;
}

interface NatsEdits {
  readonly enabled?: boolean;
  readonly encryption?: boolean;
  readonly subjectPrefix?: string;
  readonly host: ConnectionEdits;
  readonly device: ConnectionEdits;
}

const NO_EDITS: NatsEdits = { host: {}, device: {} };

function NatsSettingsPage({ environmentId }: { readonly environmentId: EnvironmentId }) {
  const gt = useGT();
  const messages = useMessages();
  const insets = useSafeAreaInsets();
  const navigation = useNavigation();
  const { presentation } = useEnvironmentPresentation(environmentId);
  const connected =
    presentation?.entry.enabled === true && presentation.connection.phase === "connected";
  const config = useAtomValue(serverEnvironment.configValueAtom(environmentId));
  const settings = config?.settings.nats;
  const status = useEnvironmentQuery(
    connected ? serverEnvironment.natsStatusLive({ environmentId, input: {} }) : null,
  );
  const canWrite = useEnvironmentScope(environmentId, AuthAccessWriteScope);
  const canUseReferences = useEnvironmentScope(environmentId, AuthProvidersManageScope);
  const updateSettings = useAtomCommand(serverEnvironment.updateSettings, {
    label: "save NATS settings",
    reportFailure: false,
  });
  // Held here so a dropped connection keeps what was typed.
  const [edits, setEdits] = useState<NatsEdits>(NO_EDITS);
  const [saving, setSaving] = useState(false);

  const form =
    config === null || settings === undefined
      ? null
      : natsForm(settings, edits, config, canUseReferences, messages);
  const editable = connected && canWrite && status.data?.source === "settings";
  const dirty = form?.dirty === true;

  usePreventRemove(dirty && editable, ({ data }) => {
    Dialog.alert(
      gt`Discard changes?`,
      gt`Your unsaved changes will be lost.`,
      [
        { text: gt`Keep editing`, style: "cancel" },
        {
          text: gt`Discard changes`,
          style: "destructive",
          onPress: () => navigation.dispatch(data.action),
        },
      ],
      { cancelable: true },
    );
  });

  const save = async () => {
    if (form === null || !form.canSave || saving) return;
    Keyboard.dismiss();
    setSaving(true);
    const result = await updateSettings({ environmentId, input: { patch: { nats: form.patch } } });
    setSaving(false);
    if (result._tag === "Success") return setEdits(NO_EDITS);
    if (isAtomCommandInterrupted(result)) return;
    Dialog.alert(
      gt`Could not save settings`,
      errorDisplayMessage(squashAtomCommandFailure(result), messages) ??
        gt`The action could not be completed. Try again.`,
    );
  };

  return (
    <SettingsScreen
      title="NATS"
      subtitle={presentation?.entry.target.label}
      guardBack={dirty && editable}
      confirm={
        editable && form !== null
          ? {
              label: gt`Save`,
              disabled: !form.canSave,
              loading: saving,
              onPress: () => void save(),
            }
          : undefined
      }
    >
      <ScreenScrollView
        contentInsetAdjustmentBehavior="automatic"
        automaticallyAdjustKeyboardInsets
        keyboardShouldPersistTaps="handled"
        showsVerticalScrollIndicator={false}
        className="flex-1"
        contentContainerClassName="gap-6 px-5 pt-4"
        contentContainerStyle={{ paddingBottom: Math.max(insets.bottom, 18) + 18 }}
      >
        {!connected ? (
          <Text className="px-2 text-base text-foreground-muted">
            {gt`Connect this environment to manage it.`}
          </Text>
        ) : form === null || status.data === null ? (
          <Text className="px-2 text-base text-foreground-muted">
            {status.error !== null
              ? gt`NATS settings aren't available. Update the environment, or check this connection's permissions.`
              : gt`Checking…`}
          </Text>
        ) : (
          <>
            <StatusSection
              status={status.data}
              enabled={form.enabled}
              toggleDisabled={!editable || saving || (!form.enabled && form.blocked)}
              blocked={editable && form.blocked}
              canWrite={canWrite}
              onToggle={(enabled) => setEdits((current) => ({ ...current, enabled }))}
            />
            {(["host", "device"] as const).map((party) => (
              <ConnectionSection
                key={party}
                party={party}
                form={form[party]}
                disabled={!editable || saving}
                onChange={(patch) =>
                  setEdits((current) => ({ ...current, [party]: { ...current[party], ...patch } }))
                }
              />
            ))}
            {status.data.source === "environment" ? null : (
              <SettingsSection separated footer={natsEncryptionDescription(messages)}>
                <ListToggleRow
                  label={gt`Encrypt traffic`}
                  value={form.encryption}
                  disabled={!editable || saving}
                  onValueChange={(encryption) =>
                    setEdits((current) => ({ ...current, encryption }))
                  }
                />
              </SettingsSection>
            )}
            <SettingsSection
              separated
              title={gt`Subject prefix`}
              problem={form.prefixProblem ?? undefined}
              footer={gt`Optional. Every NATS subject starts with it, such as acme.prod. After a change, pair devices that use NATS again.`}
            >
              <ListInputRow
                label={gt`Subject prefix`}
                value={form.subjectPrefix}
                placeholder="acme.prod"
                keyboard="verbatim"
                disabled={!editable || saving}
                onChangeText={(subjectPrefix) =>
                  setEdits((current) => ({ ...current, subjectPrefix }))
                }
              />
            </SettingsSection>
          </>
        )}
      </ScreenScrollView>
    </SettingsScreen>
  );
}

type Messages = ReturnType<typeof useMessages>;

/** One party's fields as shown, the patch that saves them and what keeps them from working. */
function connectionForm(
  party: NatsParty,
  saved: NatsConnectionSettings,
  edits: ConnectionEdits,
  hostUrl: { readonly saved: string; readonly edited: string },
  config: ServerConfig,
  canUseReferences: boolean,
  messages: Messages,
) {
  const url = edits.url ?? saved.url;
  const method = edits.method ?? saved.method;
  const user = edits.user ?? saved.user;
  const sameMethod = method === saved.method;
  const draft =
    edits.secret ?? (sameMethod ? secretSettingDraft(saved.secret) : { sourceId: null, text: "" });
  const sources = settingSecretSources(canUseReferences ? config : null, saved.secret, messages);
  const blank = isBlankSecretDraft(draft);
  const entered = blank ? "" : secretSettingDraftValue(draft, sources);
  const secret = secretForUrl(
    sameMethod ? { url: natsBrokerUrl(saved.url, hostUrl.saved), secret: saved.secret } : null,
    natsBrokerUrl(url, hostUrl.edited),
    entered ?? "",
  );
  const unchangedReference =
    isSecretReference(entered) &&
    isSecretReference(saved.secret) &&
    entered.provider === saved.secret.provider &&
    entered.reference === saved.secret.reference;
  const patch = {
    ...(url.trim() === saved.url ? {} : { url: url.trim() }),
    ...(sameMethod ? {} : { method }),
    ...(user.trim() === saved.user ? {} : { user: user.trim() }),
    ...(!sameMethod
      ? { secret: entered ?? "" }
      : entered !== undefined && entered !== "" && !unchangedReference
        ? { secret: entered }
        : {}),
  };
  const invalidReference =
    method !== "none" && entered === undefined
      ? (sources.find((source) => source.id === draft.sourceId)?.invalidReferenceMessage ??
        messages(msg("Enter a valid secret reference.")))
      : null;
  return {
    url,
    method,
    user,
    draft,
    sources,
    stored: secret.stored && draft.sourceId === null,
    patch,
    invalidReference,
    problem:
      invalidReference ??
      (secret.refused && method !== "none"
        ? messages(
            msg(
              "A saved reference doesn't follow a new URL. Save with NATS off, then enter it again.",
            ),
          )
        : natsConnectionProblem(
            party,
            { url, method, user, secret: secret.value },
            hostUrl.edited,
            messages,
          )),
    edited: Object.keys(edits).length > 0,
  };
}

function natsForm(
  settings: NatsSettings,
  edits: NatsEdits,
  config: ServerConfig,
  canUseReferences: boolean,
  messages: Messages,
) {
  const hostUrl = { saved: settings.host.url, edited: edits.host.url ?? settings.host.url };
  const party = (name: NatsParty) =>
    connectionForm(name, settings[name], edits[name], hostUrl, config, canUseReferences, messages);
  const host = party("host");
  const device = party("device");
  const enabled = edits.enabled ?? settings.enabled;
  const encryption = edits.encryption ?? settings.encryption;
  const encryptionChanged = encryption !== settings.encryption;
  const blocked = host.problem !== null || device.problem !== null;
  const invalid = host.invalidReference !== null || device.invalidReference !== null;
  const hostChanged = Object.keys(host.patch).length > 0;
  const deviceChanged = Object.keys(device.patch).length > 0;
  const subjectPrefix = edits.subjectPrefix ?? settings.subjectPrefix;
  const prefixProblem = natsSubjectPrefixProblem(subjectPrefix, messages);
  const prefixChanged = subjectPrefix.trim() !== settings.subjectPrefix;
  const dirty =
    enabled !== settings.enabled ||
    encryptionChanged ||
    prefixChanged ||
    hostChanged ||
    deviceChanged ||
    invalid;
  return {
    enabled,
    encryption,
    subjectPrefix,
    prefixProblem,
    blocked,
    dirty,
    // Once a broker is named, both say what still keeps the switch from turning on.
    host: { ...host, showProblem: enabled || host.edited || hostUrl.edited !== "" },
    device: { ...device, showProblem: enabled || device.edited || hostUrl.edited !== "" },
    canSave: dirty && !invalid && prefixProblem === null && !(enabled && blocked),
    patch: {
      ...(enabled === settings.enabled ? {} : { enabled }),
      ...(encryptionChanged ? { encryption } : {}),
      ...(prefixChanged ? { subjectPrefix: subjectPrefix.trim() } : {}),
      ...(hostChanged ? { host: host.patch } : {}),
      ...(deviceChanged ? { device: device.patch } : {}),
    },
  };
}

function StatusSection(props: {
  readonly status: NatsStatus;
  readonly enabled: boolean;
  readonly toggleDisabled: boolean;
  readonly blocked: boolean;
  readonly canWrite: boolean;
  readonly onToggle: (enabled: boolean) => void;
}) {
  const gt = useGT();
  const messages = useMessages();
  const { status } = props;
  const { label, detail, tone } = presentNatsStatus(status, messages);
  const note =
    status.source === "environment"
      ? gt`This server takes NATS from environment variables such as ${{ name: "T3CODE_NATS_URL" }}, so these settings are read-only.`
      : !props.canWrite
        ? gt`This connection does not have permission to manage the environment.`
        : props.blocked && !props.enabled
          ? gt`Complete both sign-ins to turn this on.`
          : undefined;
  return (
    <SettingsSection
      separated
      problem={tone === "warning" ? (detail ?? undefined) : undefined}
      footer={[tone === "warning" ? undefined : detail, note].filter(Boolean).join("\n")}
    >
      <ListToggleRow
        label={gt`Connect through NATS`}
        value={props.enabled}
        disabled={props.toggleDisabled}
        onValueChange={props.onToggle}
      />
      <SettingsSelectRow label={gt`Status`} value={label} actions={[]} onSelect={() => {}} />
      {status.broker === undefined ? null : (
        <SettingsSelectRow
          label={gt`Broker`}
          value={status.broker}
          actions={[]}
          onSelect={() => {}}
        />
      )}
    </SettingsSection>
  );
}

function ConnectionSection(props: {
  readonly party: NatsParty;
  readonly form: ReturnType<typeof natsForm>["host"];
  readonly disabled: boolean;
  readonly onChange: (edits: ConnectionEdits) => void;
}) {
  const gt = useGT();
  const messages = useMessages();
  const { party, form, disabled, onChange } = props;
  const { method, draft, sources } = form;
  const device = party === "device";
  const secretLabel = natsSecretLabel(method, messages);
  const source = sources.find((candidate) => candidate.id === draft.sourceId);
  const valueSource = gt({ context: "secret source: a value typed in directly" })`Value`;
  // A .creds file spans lines, which a masked field can't take.
  const multiline = method === "creds" && draft.sourceId === null;
  return (
    <SettingsSection
      separated
      title={device ? gt`Devices` : gt`This server`}
      problem={form.showProblem ? (form.problem ?? undefined) : undefined}
      footer={
        device
          ? gt`Pairing links give devices this sign-in, so use a separate NATS user.`
          : undefined
      }
    >
      <ListInputRow
        label="URL"
        keyboard="url"
        value={form.url}
        placeholder={device ? gt`Same as this server` : "tls://broker.example.com"}
        disabled={disabled}
        onChangeText={(url) => onChange({ url })}
      />
      <SettingsSelectRow
        label={gt`Sign-in`}
        value={natsSignInMethodLabel(method, messages)}
        actions={
          disabled
            ? []
            : NATS_SIGN_IN_METHODS.map((id) => ({
                id,
                title: natsSignInMethodLabel(id, messages),
                state: id === method ? ("on" as const) : ("off" as const),
              }))
        }
        onSelect={(id) => {
          const next = NATS_SIGN_IN_METHODS.find((candidate) => candidate === id);
          // A secret typed for one method means nothing to another.
          if (next !== undefined && next !== method) {
            onChange({ method: next, secret: { sourceId: null, text: "" } });
          }
        }}
      />
      {method === "password" ? (
        <ListInputRow
          label={gt`User`}
          keyboard="verbatim"
          value={form.user}
          disabled={disabled}
          onChangeText={(user) => onChange({ user })}
        />
      ) : null}
      {secretLabel === null || sources.length === 0 ? null : (
        <SettingsSelectRow
          label={gt({ context: "where a secret value comes from" })`Source`}
          value={source?.label ?? valueSource}
          actions={
            disabled
              ? []
              : [{ id: "", title: valueSource }].concat(
                  sources.map(({ id, label }) => ({ id: String(id), title: label })),
                )
          }
          onSelect={(id) => {
            const sourceId = sources.find((candidate) => candidate.id === id)?.id ?? null;
            if (sourceId !== draft.sourceId) onChange({ secret: { sourceId, text: "" } });
          }}
        />
      )}
      {secretLabel === null ? null : (
        <ListInputRow
          key={`${method}:${draft.sourceId ?? "value"}`}
          label={
            draft.sourceId === null
              ? secretLabel
              : gt({ context: "points at a value in a secret provider" })`Reference`
          }
          keyboard="verbatim"
          {...(multiline ? { multiline: true } : draft.sourceId === null ? { secret: true } : {})}
          stored={form.stored}
          placeholder={source?.referencePlaceholder ?? ""}
          value={draft.text}
          disabled={disabled}
          onChangeText={(text) => onChange({ secret: { ...draft, text } })}
        />
      )}
    </SettingsSection>
  );
}
