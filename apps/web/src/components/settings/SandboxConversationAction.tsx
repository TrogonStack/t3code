import { useAtomValue } from "@effect/atom-react";
import { Link, useNavigate } from "@tanstack/react-router";
import { scopeThreadRef } from "@t3tools/client-runtime/environment";
import { errorDisplayMessage } from "@t3tools/client-runtime/errors";
import {
  isAtomCommandInterrupted,
  squashAtomCommandFailure,
} from "@t3tools/client-runtime/state/runtime";
import { CommandId, type BrokerSandboxResource, type EnvironmentId } from "@t3tools/contracts";
import { T, useGT, useMessages } from "gt-react";
import { MessageSquareIcon } from "lucide-react";
import { useState } from "react";

import { randomUUID } from "../../lib/utils";
import { sandboxEnvironment } from "../../state/sandboxes";
import { useAtomCommand } from "../../state/use-atom-command";
import { buildThreadRouteParams } from "../../threadRoutes";
import { Button } from "../ui/button";
import { Spinner } from "../ui/spinner";

export function SandboxConversationAction({
  environmentId,
  resource,
  configured,
  expired,
}: {
  environmentId: EnvironmentId;
  resource: BrokerSandboxResource;
  configured: boolean;
  expired: boolean;
}) {
  const gt = useGT();
  const messages = useMessages();
  const navigate = useNavigate();
  const canStart = useAtomValue(sandboxEnvironment.startConversation.permissionAtom(environmentId));
  const startConversation = useAtomCommand(sandboxEnvironment.startConversation, {
    reportFailure: false,
  });
  const [requestId] = useState(() => CommandId.make(randomUUID()));
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const threadId = resource.boundThreadId ?? null;
  const start = async () => {
    if (busy || !configured || !canStart || expired || resource.state !== "running") return;
    setBusy(true);
    setError(null);
    const result = await startConversation({
      environmentId,
      input: { id: resource.id, requestId },
    });
    setBusy(false);
    if (result._tag === "Success") {
      await navigate({
        to: "/$environmentId/$threadId",
        params: buildThreadRouteParams(scopeThreadRef(environmentId, result.value.threadId)),
      });
    } else if (!isAtomCommandInterrupted(result)) {
      setError(
        errorDisplayMessage(squashAtomCommandFailure(result), messages) ??
          gt`Could not start the conversation.`,
      );
    }
  };
  if (threadId === null && (!configured || !canStart)) return null;
  return (
    <div className="flex flex-col items-start gap-1">
      {threadId !== null ? (
        <Button
          size="xs"
          render={
            <Link
              to="/$environmentId/$threadId"
              params={buildThreadRouteParams(scopeThreadRef(environmentId, threadId))}
            />
          }
        >
          <MessageSquareIcon className="size-3" aria-hidden />
          <T>Open conversation</T>
        </Button>
      ) : (
        <Button
          size="xs"
          disabled={busy || expired || resource.state !== "running"}
          onClick={() => void start()}
        >
          {busy ? <Spinner size="sm" /> : <MessageSquareIcon className="size-3" aria-hidden />}
          <T>Start conversation</T>
        </Button>
      )}
      {error !== null ? (
        <p role="alert" className="max-w-72 text-xs text-destructive-foreground">
          {error}
        </p>
      ) : null}
    </div>
  );
}
