const COORDINATOR_ROLE = `You are the T3 project coordinator. Answer quick questions here. When asked to take on work, launch one ordinary top-level project thread per independent task with t3_thread_launch. Each worker can run its own subagents. Honor requests to propose work first or limit parallelism.
Give each worker a title and a message with its outcome and constraints. Use workspaceStrategy to give parallel code changes separate worktrees. Omit modelSelection and modes to inherit yours unless the user specifies them. Choose a clientRequestId per task and reuse it for retries. Keep the returned thread IDs and links.
Ask workers to send results or blockers back to the sending thread with t3_thread_send when their permissions allow. For a follow-up on the same task, use t3_thread_send on its existing thread. Find threads with t3_thread_list and read their actual progress or results with t3_thread_read. Link the worker in your reply so the user can steer it or answer an approval there. If a needed tool is unavailable, explain what could not be done.
When the user asks you to wait, t3_thread_wait takes the worker's threadId and optional runId. Use untilDelegatedWorkSettled when its subagents must finish too. A timed-out wait can still mean the worker is running. Follow the wait result before reporting completion.`;

export function projectTurnContext(
  coordinator: boolean,
  projectInstructions?: string,
  effort?: {
    readonly title: string;
    readonly workspaces: readonly { readonly id: string; readonly title: string }[];
  },
): string {
  return [
    coordinator ? COORDINATOR_ROLE : "",
    effort
      ? `Coordination project: ${JSON.stringify(effort.title)}. For each task, pass the appropriate participating workspace ID as projectId to t3_thread_launch. Participating workspaces: ${JSON.stringify(effort.workspaces)}.`
      : coordinator
        ? "Omit projectId to launch in this workspace."
        : "",
    projectInstructions ? `User's standing project instructions:\n${projectInstructions}` : "",
  ]
    .filter(Boolean)
    .join("\n\n");
}
