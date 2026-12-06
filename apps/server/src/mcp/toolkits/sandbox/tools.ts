import {
  BrokerSandboxExecInput,
  BrokerSandboxExecResult,
  OrchestratorMcpFailure,
} from "@t3tools/contracts";
import * as Schema from "effect/Schema";
import { McpSchema, Tool, Toolkit } from "effect/ai";

import * as ThreadManagement from "../../../orchestration-v2/ThreadManagementService.ts";
import * as BrokerSandboxes from "../../../workspace/BrokerSandboxes.ts";
import * as McpInvocationContext from "../../McpInvocationContext.ts";

const SandboxExecTool = Tool.make("sandbox_exec", {
  description:
    "Run a shell command inside the external sandbox bound to this conversation. Use shell commands to read or write sandbox files. The command never runs on the T3 server. Execution stops after 20 seconds; stdout and stderr are limited to 16 KiB each. Available only in a full-access conversation.",
  parameters: Schema.Struct({ command: BrokerSandboxExecInput.fields.command }),
  success: BrokerSandboxExecResult,
  failure: OrchestratorMcpFailure,
  failureMode: "return",
  dependencies: [
    BrokerSandboxes.BrokerSandboxes,
    McpInvocationContext.McpInvocationContext,
    ThreadManagement.ThreadManagementService,
  ],
})
  .annotate(Tool.Title, "Run a sandbox command")
  .annotate(Tool.Readonly, false)
  .annotate(Tool.Destructive, true)
  .annotate(Tool.Idempotent, false)
  .annotate(Tool.OpenWorld, false)
  .annotate(McpSchema.EnabledWhen, McpInvocationContext.hiddenFromOutsideClients);

export const SandboxToolkit = Toolkit.make(SandboxExecTool);
