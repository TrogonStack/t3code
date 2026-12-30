import {
  NATS_SIGN_IN_METHODS,
  type NatsParty,
  natsBrokerUrl,
  natsConnectionProblem,
  natsEncryptionDescription,
  natsSecretLabel,
  natsSignInMethodLabel,
  natsSubjectPrefixProblem,
  presentNatsStatus,
} from "@t3tools/client-runtime/nats-settings";
import { AuthAccessWriteScope, AuthProvidersManageScope } from "@t3tools/contracts/auth";
import type { EnvironmentId } from "@t3tools/contracts/baseSchemas";
import type {
  NatsConnectionSettings,
  NatsSettings,
  NatsSettingsPatch,
  NatsSignInMethod,
} from "@t3tools/contracts/nats";
import { isSecretReference } from "@t3tools/contracts/settingsSecretValue";
import { T, useGT, useMessages } from "gt-react";
import { useId, useRef, useState } from "react";

import { useUpdateEnvironmentSettings } from "../../hooks/useSettings";
import { useEnvironmentQuery } from "../../state/query";
import { serverEnvironment } from "../../state/server";
import { useEnvironmentScope } from "../../state/session";
import { Button } from "../ui/button";
import { Input } from "../ui/input";
import { Label } from "../ui/label";
import { Select, SelectItem, SelectPopup, SelectTrigger, SelectValue } from "../ui/select";
import { Switch } from "../ui/switch";
import { Textarea } from "../ui/textarea";
import { SecretSourceInput, type SecretSource, useSecretSources } from "./SecretSourceInput";
import { SettingsRow, SettingsSection } from "./settingsLayout";
import { useSearchableSetting } from "./settingsSearch";

type ConnectionEdits = Partial<NatsConnectionSettings>;

const NO_EDITS: Record<NatsParty, ConnectionEdits> = { host: {}, device: {} };
const NO_SOURCES: ReadonlyArray<SecretSource> = [];

/**
 * The server drops a kept secret when the broker changes, and one sign-in's secret is no use to
 * another, so either change starts the field empty.
 */
function editedConnection(
  saved: NatsConnectionSettings,
  edits: ConnectionEdits,
  hostUrl: { readonly saved: string; readonly edited: string },
) {
  const kept =
    natsBrokerUrl(edits.url ?? saved.url, hostUrl.edited) ===
      natsBrokerUrl(saved.url, hostUrl.saved) &&
    (edits.method === undefined || edits.method === saved.method);
  const secret = edits.secret ?? (kept ? saved.secret : "");
  return {
    connection: { ...saved, ...edits, secret },
    patch: kept || saved.secret === "" ? edits : { ...edits, secret },
  };
}

export function NatsSettingsSection({
  environmentId,
  settings,
}: {
  readonly environmentId: EnvironmentId;
  readonly settings: NatsSettings;
}) {
  const gt = useGT();
  const m = useMessages();
  const searchableSetting = useSearchableSetting();
  const canWrite = useEnvironmentScope(environmentId, AuthAccessWriteScope);
  const canManageProviders = useEnvironmentScope(environmentId, AuthProvidersManageScope);
  const configuredSources = useSecretSources(environmentId);
  const sources = canManageProviders ? configuredSources : NO_SOURCES;
  const updateSettings = useUpdateEnvironmentSettings(environmentId);
  const status = useEnvironmentQuery(
    serverEnvironment.natsStatusLive({ environmentId, input: {} }),
    m,
  );
  const [edits, setEdits] = useState(NO_EDITS);
  const [prefixEdit, setPrefixEdit] = useState<string | null>(null);
  const prefixId = useId();
  const [invalid, setInvalid] = useState<Record<NatsParty, boolean>>({
    host: false,
    device: false,
  });
  const [saving, setSaving] = useState(false);
  const [revision, setRevision] = useState(0);

  // A server without NATS has no status to stream.
  if (status.data === null || status.error !== null) return null;

  const fromEnvironment = status.data.source === "environment";
  const presentation = presentNatsStatus(status.data, m);
  const hostUrl = { saved: settings.host.url, edited: edits.host.url ?? settings.host.url };
  const host = editedConnection(settings.host, edits.host, hostUrl);
  const device = editedConnection(settings.device, edits.device, hostUrl);
  const hostProblem = natsConnectionProblem("host", host.connection, host.connection.url, m);
  const deviceProblem = natsConnectionProblem("device", device.connection, host.connection.url, m);
  const prefix = prefixEdit ?? settings.subjectPrefix;
  const prefixProblem = natsSubjectPrefixProblem(prefix, m);
  const prefixChanged = prefix.trim() !== settings.subjectPrefix;
  const savedProblem =
    natsConnectionProblem("host", settings.host, settings.host.url, m) ??
    natsConnectionProblem("device", settings.device, settings.host.url, m);
  const dirty =
    prefixChanged || Object.keys(edits.host).length > 0 || Object.keys(edits.device).length > 0;

  const edit = <Field extends keyof NatsConnectionSettings>(
    party: NatsParty,
    field: Field,
    value: NatsConnectionSettings[Field] | undefined,
  ) =>
    setEdits((current) => {
      const next: ConnectionEdits = { ...current[party], [field]: value };
      if (value === undefined || value === settings[party][field]) delete next[field];
      return { ...current, [party]: next };
    });

  const save = () => {
    const nats: NatsSettingsPatch = {
      ...(prefixChanged ? { subjectPrefix: prefix.trim() } : {}),
      host: host.patch,
      device: device.patch,
    };
    setSaving(true);
    updateSettings(
      { nats },
      {
        onSaved: () => {
          setEdits(NO_EDITS);
          setPrefixEdit(null);
          setRevision((current) => current + 1);
          setSaving(false);
        },
        onFailed: () => setSaving(false),
      },
    );
  };

  const fields = (party: NatsParty) => (
    <NatsConnectionFields
      key={`${party}-${revision}`}
      environmentId={environmentId}
      party={party}
      saved={settings[party]}
      connection={party === "host" ? host.connection : device.connection}
      secretEdited={edits[party].secret !== undefined}
      sources={sources}
      problem={fromEnvironment ? null : party === "host" ? hostProblem : deviceProblem}
      disabled={!canWrite || fromEnvironment || saving}
      onEdit={(field, value) => edit(party, field, value)}
      onValidityChange={(valid) => setInvalid((current) => ({ ...current, [party]: !valid }))}
    />
  );

  return (
    <SettingsSection {...searchableSetting("nats")}>
      <SettingsRow
        title={gt`Connect over NATS`}
        description={gt`Lets your devices reach this environment through a NATS broker.`}
        status={
          <span role="status" className="block">
            <span
              className={
                presentation.tone === "warning"
                  ? "text-warning"
                  : presentation.tone === "ok"
                    ? "text-success-foreground"
                    : undefined
              }
            >
              {presentation.label}
            </span>
            {status.data.broker ? (
              <>
                {" · "}
                <bdi>{status.data.broker}</bdi>
              </>
            ) : null}
            {presentation.detail ? (
              <span className="block wrap-anywhere">{presentation.detail}</span>
            ) : null}
            {fromEnvironment ? (
              <span className="block">
                <T>The T3CODE_NATS environment variables are in use, so these fields are off.</T>
              </span>
            ) : null}
          </span>
        }
        control={
          <Switch
            checked={fromEnvironment ? status.data.state !== "off" : settings.enabled}
            disabled={
              !canWrite ||
              fromEnvironment ||
              saving ||
              (!settings.enabled && (dirty || savedProblem !== null))
            }
            aria-label={gt`Connect over NATS`}
            onCheckedChange={(enabled) => updateSettings({ nats: { enabled } })}
          />
        }
      />
      <SettingsRow title={gt`Host connection`} description={gt`How this environment signs in.`}>
        {fields("host")}
      </SettingsRow>
      <SettingsRow
        title={gt`Device connection`}
        description={gt`Pairing links give devices this sign-in, so make it a separate NATS user from the host's.`}
      >
        {fields("device")}
      </SettingsRow>
      {fromEnvironment ? null : (
        <SettingsRow
          title={gt`Encrypt traffic`}
          description={natsEncryptionDescription(m)}
          control={
            <Switch
              checked={settings.encryption}
              disabled={!canWrite || saving}
              aria-label={gt`Encrypt traffic`}
              onCheckedChange={(encryption) => updateSettings({ nats: { encryption } })}
            />
          }
        />
      )}
      <SettingsRow
        title={<label htmlFor={prefixId}>{gt`Subject prefix`}</label>}
        description={gt`Optional. Every NATS subject starts with it, such as acme.prod. After a change, pair devices that use NATS again.`}
      >
        <div className="grid gap-1.5 pt-3 pb-1">
          <Input
            id={prefixId}
            size="sm"
            dir="ltr"
            autoComplete="off"
            spellCheck={false}
            placeholder="acme.prod"
            disabled={!canWrite || fromEnvironment || saving}
            aria-invalid={prefixProblem !== null}
            value={prefix}
            onChange={(event) => setPrefixEdit(event.target.value)}
          />
          {prefixProblem === null ? null : (
            <p className="text-xs text-muted-foreground">{prefixProblem}</p>
          )}
        </div>
      </SettingsRow>
      <div className="flex justify-end px-3 py-3 sm:px-4">
        <Button
          size="xs"
          disabled={
            !canWrite ||
            fromEnvironment ||
            saving ||
            !dirty ||
            prefixProblem !== null ||
            invalid.host ||
            invalid.device ||
            (settings.enabled && (hostProblem !== null || deviceProblem !== null))
          }
          onClick={save}
        >
          {saving ? gt`Saving…` : gt({ context: "verb" })`Save`}
        </Button>
      </div>
    </SettingsSection>
  );
}

function NatsConnectionFields({
  environmentId,
  party,
  saved,
  connection,
  secretEdited,
  sources,
  problem,
  disabled,
  onEdit,
  onValidityChange,
}: {
  readonly environmentId: EnvironmentId;
  readonly party: NatsParty;
  readonly saved: NatsConnectionSettings;
  readonly connection: NatsConnectionSettings;
  readonly secretEdited: boolean;
  readonly sources: ReadonlyArray<SecretSource>;
  readonly problem: string | null;
  readonly disabled: boolean;
  readonly onEdit: <Field extends keyof NatsConnectionSettings>(
    field: Field,
    value: NatsConnectionSettings[Field] | undefined,
  ) => void;
  readonly onValidityChange: (valid: boolean) => void;
}) {
  const gt = useGT();
  const m = useMessages();
  const id = useId();
  const fileRef = useRef<HTMLInputElement>(null);
  const secretLabel = natsSecretLabel(connection.method, m);
  const typed = typeof connection.secret === "string" ? connection.secret : "";
  const draft = secretEdited ? typed : "";
  const configured = !secretEdited && typed !== "";
  // Emptying the field returns to a saved literal; a saved reference is cleared instead.
  const editTyped = (value: string) =>
    onEdit("secret", value === "" && !isSecretReference(saved.secret) ? undefined : value);

  return (
    <fieldset disabled={disabled} className="grid gap-3 pt-3 pb-1 sm:grid-cols-2">
      <div className="grid gap-1.5 sm:col-span-2">
        <Label htmlFor={`${id}-url`}>
          <T>Broker URL</T>
        </Label>
        <Input
          id={`${id}-url`}
          size="sm"
          dir="ltr"
          autoComplete="off"
          spellCheck={false}
          placeholder={
            party === "host" ? "tls://nats.example.com:4222" : "wss://nats.example.com:443"
          }
          value={connection.url}
          onChange={(event) => onEdit("url", event.target.value)}
        />
      </div>
      <div className="grid content-start gap-1.5">
        <Label htmlFor={`${id}-method`}>
          <T>Sign-in method</T>
        </Label>
        <Select
          value={connection.method}
          disabled={disabled}
          onValueChange={(next) => {
            if (next === null) return;
            onValidityChange(true);
            onEdit("secret", undefined);
            onEdit("method", next as NatsSignInMethod);
          }}
        >
          <SelectTrigger id={`${id}-method`} size="sm">
            <SelectValue>{natsSignInMethodLabel(connection.method, m)}</SelectValue>
          </SelectTrigger>
          <SelectPopup align="start" alignItemWithTrigger={false}>
            {NATS_SIGN_IN_METHODS.map((method) => (
              <SelectItem key={method} value={method}>
                {natsSignInMethodLabel(method, m)}
              </SelectItem>
            ))}
          </SelectPopup>
        </Select>
      </div>
      {connection.method === "password" ? (
        <div className="grid content-start gap-1.5">
          <Label htmlFor={`${id}-user`}>
            <T>User</T>
          </Label>
          <Input
            id={`${id}-user`}
            size="sm"
            dir="ltr"
            autoComplete="off"
            spellCheck={false}
            value={connection.user}
            onChange={(event) => onEdit("user", event.target.value)}
          />
        </div>
      ) : null}
      {secretLabel === null ? null : (
        <div className="grid content-start gap-1.5 sm:col-span-2">
          <Label htmlFor={`${id}-secret`}>{secretLabel}</Label>
          <SecretSourceInput
            key={connection.method}
            id={`${id}-secret`}
            size="sm"
            aria-label={secretLabel}
            environmentId={environmentId}
            configured={configured}
            value={isSecretReference(connection.secret) ? connection.secret : draft}
            sources={sources}
            onValidityChange={onValidityChange}
            onChange={(event) => editTyped(event.target.value)}
            onSecretChange={(secret) =>
              onEdit("secret", secret ?? (isSecretReference(saved.secret) ? "" : undefined))
            }
            {...(connection.method === "creds"
              ? {
                  typedField: (
                    <div className="grid min-w-0 flex-1 justify-items-start gap-1.5">
                      <div
                        className={draft ? "w-full [-webkit-text-security:disc]" : "w-full"}
                        data-broadcast-private
                      >
                        <Textarea
                          id={`${id}-secret`}
                          size="sm"
                          rows={3}
                          dir="ltr"
                          autoComplete="off"
                          spellCheck={false}
                          data-1p-ignore
                          data-lpignore="true"
                          data-bwignore
                          placeholder={
                            configured
                              ? gt`Saved, paste to replace`
                              : gt`Paste the .creds file here`
                          }
                          value={draft}
                          onChange={(event) => editTyped(event.target.value)}
                        />
                      </div>
                      <input
                        ref={fileRef}
                        type="file"
                        accept=".creds"
                        className="hidden"
                        onChange={(event) => {
                          const file = event.target.files?.[0];
                          event.target.value = "";
                          if (file) void file.text().then(editTyped);
                        }}
                      />
                      <Button
                        type="button"
                        size="xs"
                        variant="outline"
                        onClick={() => fileRef.current?.click()}
                      >
                        <T>Choose file</T>
                      </Button>
                    </div>
                  ),
                }
              : {})}
          />
        </div>
      )}
      {problem === null ? null : (
        <p className="text-xs text-muted-foreground sm:col-span-2">{problem}</p>
      )}
    </fieldset>
  );
}
