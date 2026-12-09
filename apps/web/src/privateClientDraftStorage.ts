import { parseScopedThreadKey } from "@t3tools/client-runtime/environment";

type DraftState = {
  draftsByThreadKey: Record<string, unknown>;
  draftThreadsByThreadKey: Record<string, { environmentId: string }>;
  logicalProjectDraftThreadKeyByLogicalProjectKey: Record<string, string>;
};
type StoredDrafts = { version: number; state: DraftState };
type Document = { revision: number; content: string | null };

function draftsForEnvironment(document: StoredDrafts, environmentId: string): StoredDrafts {
  const sessions = Object.fromEntries(
    Object.entries(document.state.draftThreadsByThreadKey).filter(
      ([, draft]) => draft.environmentId === environmentId,
    ),
  );
  return {
    version: document.version,
    state: {
      draftThreadsByThreadKey: sessions,
      draftsByThreadKey: Object.fromEntries(
        Object.entries(document.state.draftsByThreadKey).filter(
          ([key]) =>
            Object.hasOwn(sessions, key) ||
            parseScopedThreadKey(key)?.environmentId === environmentId,
        ),
      ),
      logicalProjectDraftThreadKeyByLogicalProjectKey: Object.fromEntries(
        Object.entries(document.state.logicalProjectDraftThreadKeyByLogicalProjectKey).filter(
          ([, key]) => Object.hasOwn(sessions, key),
        ),
      ),
    },
  };
}

function mergeDrafts(left: StoredDrafts, right: StoredDrafts): StoredDrafts {
  return {
    version: right.version,
    state: {
      draftsByThreadKey: { ...left.state.draftsByThreadKey, ...right.state.draftsByThreadKey },
      draftThreadsByThreadKey: {
        ...left.state.draftThreadsByThreadKey,
        ...right.state.draftThreadsByThreadKey,
      },
      logicalProjectDraftThreadKeyByLogicalProjectKey: {
        ...left.state.logicalProjectDraftThreadKeyByLogicalProjectKey,
        ...right.state.logicalProjectDraftThreadKeyByLogicalProjectKey,
      },
    },
  };
}

function parseDocument(content: string): StoredDrafts {
  const value: unknown = JSON.parse(content);
  if (
    typeof value !== "object" ||
    value === null ||
    !("version" in value) ||
    typeof value.version !== "number" ||
    !("state" in value) ||
    typeof value.state !== "object" ||
    value.state === null
  )
    throw new Error("The server draft format is not valid.");
  for (const key of [
    "draftsByThreadKey",
    "draftThreadsByThreadKey",
    "logicalProjectDraftThreadKeyByLogicalProjectKey",
  ]) {
    if (
      !(key in value.state) ||
      typeof Reflect.get(value.state, key) !== "object" ||
      Reflect.get(value.state, key) === null ||
      Array.isArray(Reflect.get(value.state, key))
    )
      throw new Error("The server draft format is not valid.");
  }
  return value as StoredDrafts;
}

// A server that can't serve drafts (an older release, or one unreachable right now) is left
// untouched: its drafts stay in this window until a later read succeeds.
export function createPrivateDraftStorage(transport: {
  environments: () => Promise<readonly string[]>;
  read: (environmentId: string) => Promise<Document>;
  save: (environmentId: string, input: { revision: number; content: string }) => Promise<Document>;
}) {
  const revisions = new Map<string, number>();
  let unavailable = new Set<string>();
  let queue: Promise<unknown> = Promise.resolve();
  let hydrated = false;
  return {
    unavailableCount: () => unavailable.size,
    async read() {
      await queue;
      const environments = await transport.environments();
      const loaded: Array<{ environmentId: string; document: StoredDrafts }> = [];
      const nextRevisions = new Map<string, number>();
      const nextUnavailable = new Set<string>();
      for (const environmentId of environments) {
        const result = await transport.read(environmentId).catch(() => null);
        if (result === null) {
          nextUnavailable.add(environmentId);
          continue;
        }
        nextRevisions.set(environmentId, result.revision);
        if (result.content === null) continue;
        loaded.push({
          environmentId,
          document: draftsForEnvironment(parseDocument(result.content), environmentId),
        });
      }
      // Drafts written by a different client release can't share one store; leave those servers alone.
      const version = Math.max(...loaded.map((entry) => entry.document.version));
      let merged: StoredDrafts | null = null;
      for (const { environmentId, document } of loaded) {
        if (document.version !== version) {
          nextRevisions.delete(environmentId);
          nextUnavailable.add(environmentId);
          continue;
        }
        merged = merged === null ? document : mergeDrafts(merged, document);
      }
      revisions.clear();
      for (const [id, revision] of nextRevisions) revisions.set(id, revision);
      unavailable = nextUnavailable;
      hydrated = true;
      return merged === null ? null : JSON.stringify(merged);
    },
    save(content: string) {
      const document = parseDocument(content);
      const next = queue.then(async () => {
        if (!hydrated) throw new Error("Load the server drafts before saving.");
        const environments = await transport.environments();
        if (environments.length === 0)
          throw new Error("Connect to the private server to save drafts.");
        for (const environmentId of revisions.keys()) {
          if (!environments.includes(environmentId))
            throw new Error("A draft server disconnected. Keep this window open and reconnect.");
        }
        for (const environmentId of environments) {
          if (!revisions.has(environmentId) && !unavailable.has(environmentId))
            throw new Error("Load the new server drafts before saving.");
        }
        for (const environmentId of environments) {
          const revision = revisions.get(environmentId);
          if (revision === undefined) continue;
          const result = await transport.save(environmentId, {
            revision,
            content: JSON.stringify(draftsForEnvironment(document, environmentId)),
          });
          revisions.set(environmentId, result.revision);
        }
      });
      queue = next.catch(() => undefined);
      return next;
    },
  };
}
