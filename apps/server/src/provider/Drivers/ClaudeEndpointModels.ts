/**
 * The model list of a custom `ANTHROPIC_BASE_URL`. Claude Code reports its own models whatever the
 * endpoint serves, so only the endpoint can say which of them it offers.
 * @module provider/Drivers/ClaudeEndpointModels
 */
import * as Duration from "effect/Duration";
import * as Effect from "effect/Effect";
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
