import * as Context from "effect/Context";
import * as Config from "effect/Config";
import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import * as Schema from "effect/Schema";

import * as ManagedWorkspaceSlots from "./ManagedWorkspaceSlots.ts";

type Scope = "entry" | "subtree";

const configured = Config.option(Config.String("T3CODE_MANAGED_WORKSPACE_CONFIG"));

export class WorkspaceHostAccessError extends Schema.TaggedError<WorkspaceHostAccessError>()(
  "WorkspaceHostAccessError",
  {
    reason: Schema.Literals(["guest-workspace", "custody-unavailable"]),
    cause: Schema.optional(Schema.Defect()),
  },
) {
  override get message(): string {
    return this.reason === "guest-workspace"
      ? "This workspace is managed by a sandbox and cannot be accessed from the host."
      : "Could not verify host access to the workspace.";
  }
}

export class WorkspaceHostAccess extends Context.Reference<
  (target: string, scope?: Scope) => Effect.Effect<boolean, WorkspaceHostAccessError>
>("t3/workspace/WorkspaceHostAccess", {
  defaultValue: () => () =>
    configured.pipe(
      Effect.mapError(
        (cause) => new WorkspaceHostAccessError({ reason: "custody-unavailable", cause }),
      ),
      Effect.flatMap((maybeConfig) =>
        maybeConfig._tag === "None"
          ? Effect.succeed(false)
          : Effect.fail(new WorkspaceHostAccessError({ reason: "custody-unavailable" })),
      ),
    ),
}) {}

// Untraced: guard called on every host filesystem, Git, and search path inside already-traced operations.
export const assertPath = Effect.fnUntraced(function* (target: string, scope: Scope = "entry") {
  const isGuestPath = yield* WorkspaceHostAccess;
  const restricted = yield* isGuestPath(target, scope);
  if (restricted) return yield* new WorkspaceHostAccessError({ reason: "guest-workspace" });
});

export const isHostPath = (target: string, scope?: Scope) =>
  assertPath(target, scope).pipe(Effect.isSuccess);

export const layer = Layer.effect(
  WorkspaceHostAccess,
  Effect.map(
    ManagedWorkspaceSlots.ManagedWorkspaceSlots,
    (service) => (target: string, scope?: Scope) =>
      service
        .isGuestWorkspacePath(target, scope)
        .pipe(
          Effect.mapError(
            (cause) => new WorkspaceHostAccessError({ reason: "custody-unavailable", cause }),
          ),
        ),
  ),
).pipe(Layer.provide(ManagedWorkspaceSlots.layer));
