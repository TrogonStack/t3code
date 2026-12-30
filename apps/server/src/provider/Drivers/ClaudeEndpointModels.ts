/**
 * Claude Code reports its own models whatever the endpoint serves. Check the endpoint's catalog
 * before offering those models.
 * @module provider/Drivers/ClaudeEndpointModels
 */
import type { ResolvedProviderInstanceEnvironment } from "@t3tools/contracts/providerInstance";
import * as Duration from "effect/Duration";
import * as Effect from "effect/Effect";
import * as Redacted from "effect/Redacted";
import * as Schema from "effect/Schema";
import * as FetchHttpClient from "effect/http/FetchHttpClient";
import * as HttpClient from "effect/http/HttpClient";
import * as HttpClientRequest from "effect/http/HttpClientRequest";
import * as HttpClientResponse from "effect/http/HttpClientResponse";

const LIST_TIMEOUT = Duration.seconds(3);

const ModelList = Schema.Struct({
  data: Schema.Array(Schema.Struct({ id: Schema.String })),
  has_more: Schema.optional(Schema.NullOr(Schema.Boolean)),
});

/**
 * The model ids `baseUrl` lists, or undefined when it has no complete list: a failed request, an
 * empty or partial list, or a wildcard route such as `anthropic/*`.
 */
export const listClaudeEndpointModels = Effect.fn("listClaudeEndpointModels")(function* (
  baseUrl: string,
  environment: NodeJS.ProcessEnv,
): Effect.fn.Return<ReadonlyArray<string> | undefined, never, HttpClient.HttpClient> {
  const client = yield* HttpClient.HttpClient;
  // Settings can name another endpoint, which the environment's credentials are not for.
  const ownsCredentials = environment.ANTHROPIC_BASE_URL?.trim() === baseUrl.trim();
  const token = ownsCredentials ? environment.ANTHROPIC_AUTH_TOKEN?.trim() : undefined;
  const apiKey = ownsCredentials ? environment.ANTHROPIC_API_KEY?.trim() : undefined;
  const request = HttpClientRequest.get(
    `${baseUrl.trim().replace(/\/+$/, "")}/v1/models?limit=1000`,
  ).pipe(
    HttpClientRequest.setHeaders({
      accept: "application/json",
      "anthropic-version": "2023-06-01",
      ...(token ? { authorization: `Bearer ${token}` } : {}),
      ...(apiKey ? { "x-api-key": apiKey } : {}),
    }),
  );
  const list = yield* client.execute(request).pipe(
    Effect.flatMap(HttpClientResponse.filterStatusOk),
    Effect.flatMap(HttpClientResponse.schemaBodyJson(ModelList)),
    // A redirect would forward the API key header to another host.
    Effect.provideService(FetchHttpClient.RequestInit, { redirect: "error" }),
    Effect.timeout(LIST_TIMEOUT),
    Effect.orElseSucceed(() => undefined),
  );
  const ids = list?.data.map((model) => model.id) ?? [];
  return ids.length === 0 || list?.has_more === true || ids.some((id) => id.includes("*"))
    ? undefined
    : ids;
});

export interface ClaudeBedrockGateway {
  readonly baseUrl: string;
  readonly bearer: Redacted.Redacted<string> | undefined;
  readonly regionPrefix: string | undefined;
  readonly routes: ReadonlyArray<string> | undefined;
}

export function resolveClaudeBedrockGateway(
  environment: NodeJS.ProcessEnv,
  instance: ResolvedProviderInstanceEnvironment,
  platform: NodeJS.Platform,
): ClaudeBedrockGateway | undefined {
  const baseUrl = environment.ANTHROPIC_BEDROCK_BASE_URL?.trim();
  if (!baseUrl || !/^(1|true)$/i.test(environment.CLAUDE_CODE_USE_BEDROCK?.trim() ?? ""))
    return undefined;

  // An instance override of either field breaks the inherited credential pair.
  const override = (key: string) =>
    instance.findLast(({ name }) => (platform === "win32" ? name.toUpperCase() : name) === key);
  const instanceUrl = override("ANTHROPIC_BEDROCK_BASE_URL");
  const instanceBearer = override("AWS_BEARER_TOKEN_BEDROCK");
  let token: string | undefined;
  if (instanceUrl) {
    token = instanceBearer?.value?.trim();
  } else if (!instanceBearer) {
    token = environment.AWS_BEARER_TOKEN_BEDROCK?.trim();
  }

  // Passive checks cannot run apiKeyHelper. Keep the configured routes available if discovery fails.
  const routes = Object.entries(environment).flatMap(([key, value]) =>
    /^ANTHROPIC_DEFAULT_[A-Z]+_MODEL$/.test(key) && value?.trim() ? [value.trim()] : [],
  );
  return {
    baseUrl: baseUrl.replace(/\/+$/, ""),
    bearer: token ? Redacted.make(token) : undefined,
    regionPrefix: environment.ANTHROPIC_BEDROCK_REGION_PREFIX?.trim().replace(/\.$/, ""),
    routes: routes.length > 0 ? routes : undefined,
  };
}

const BedrockProfile = Schema.Struct({ inferenceProfileId: Schema.String, status: Schema.String });
const BedrockProfileList = Schema.Struct({
  inferenceProfileSummaries: Schema.Array(BedrockProfile),
  nextToken: Schema.optional(Schema.NullOr(Schema.String)),
});

// ListInferenceProfiles can return ACTIVE profiles the caller cannot read. Check metadata only:
// model invocations cost money and require a separate permission.
export const listClaudeBedrockModels = Effect.fn("listClaudeBedrockModels")(
  function* ({ baseUrl, bearer, regionPrefix }: ClaudeBedrockGateway) {
    const client = yield* HttpClient.HttpClient;
    const headers = {
      accept: "application/json",
      ...(bearer ? { authorization: `Bearer ${Redacted.value(bearer)}` } : {}),
    };
    const url = `${baseUrl}/inference-profiles`;
    const list = yield* client
      .get(`${url}?type=SYSTEM_DEFINED`, { headers })
      .pipe(
        Effect.flatMap(HttpClientResponse.filterStatusOk),
        Effect.flatMap(HttpClientResponse.schemaBodyJson(BedrockProfileList)),
      );
    if (list.nextToken) return undefined;
    const ids = new Set<string>();
    for (const { inferenceProfileId: id, status } of list.inferenceProfileSummaries) {
      if (status !== "ACTIVE" || !/^[a-z0-9-]+\.anthropic\.claude-[a-z0-9.:-]+$/.test(id)) continue;
      if (!regionPrefix || id.startsWith(`${regionPrefix}.`)) ids.add(id);
    }
    if (ids.size === 0 || ids.size > 32) return undefined;

    const profiles = yield* Effect.forEach(
      ids,
      (id) =>
        Effect.gen(function* () {
          const response = yield* client.get(`${url}/${encodeURIComponent(id)}`, { headers });
          if (response.status === 403 || response.status === 404) return undefined;
          const detail = yield* HttpClientResponse.filterStatusOk(response).pipe(
            Effect.flatMap(HttpClientResponse.schemaBodyJson(BedrockProfile)),
          );
          return detail.inferenceProfileId === id && detail.status === "ACTIVE" ? id : undefined;
        }),
      { concurrency: 4 },
    );
    // A gateway can reject the entire control plane even when model calls work.
    const readable = profiles.filter((id) => id !== undefined);
    return readable.length > 0 ? readable : undefined;
  },
  Effect.provideService(FetchHttpClient.RequestInit, { redirect: "error" }),
  Effect.timeout(Duration.seconds(8)),
  Effect.orElseSucceed(() => undefined),
);
