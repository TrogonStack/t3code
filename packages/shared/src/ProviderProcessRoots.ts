import * as Context from "effect/Context";

export interface ProviderProcessRootsShape {
  /** Records a provider process for a thread; call the result when it exits. */
  readonly register: (threadId: string, pid: number) => () => void;
  readonly rootsOf: (threadId: string) => ReadonlyArray<number>;
}

function makeProviderProcessRoots(): ProviderProcessRootsShape {
  const roots = new Map<string, Array<number>>();
  return {
    register: (threadId, pid) => {
      roots.set(threadId, [...(roots.get(threadId) ?? []), pid]);
      return () => {
        const remaining = (roots.get(threadId) ?? []).filter((candidate) => candidate !== pid);
        if (remaining.length === 0) roots.delete(threadId);
        else roots.set(threadId, remaining);
      };
    },
    rootsOf: (threadId) => roots.get(threadId) ?? [],
  };
}

// One registry per process, so adapters and the server see the same roots without wiring.
const shared = makeProviderProcessRoots();

export const ProviderProcessRoots = Context.Reference<ProviderProcessRootsShape>(
  "@t3tools/shared/ProviderProcessRoots",
  { defaultValue: () => shared },
);
