#!/usr/bin/env node
import * as NodeRuntime from "@effect/platform-node/NodeRuntime";
import * as NodeServices from "@effect/platform-node/NodeServices";
import * as Effect from "effect/Effect";
import * as FileSystem from "effect/FileSystem";
import * as Path from "effect/Path";
import * as Schema from "effect/Schema";
import * as Argument from "effect/cli/Argument";
import * as Command from "effect/cli/Command";
import * as ChildProcess from "effect/process/ChildProcess";
import * as ChildProcessSpawner from "effect/process/ChildProcessSpawner";

class SchemaRevisionMismatch extends Schema.TaggedError<SchemaRevisionMismatch>()(
  "SchemaRevisionMismatch",
  {},
) {
  override get message(): string {
    return "Unexpected TrogonAI schema revision.";
  }
}

const commands = {
  "git-diff": "git",
  "buf-build": "mise",
  "buf-generate": "mise",
  format: "vp",
} as const;

class GenerationError extends Schema.TaggedError<GenerationError>()("GenerationError", {
  stage: Schema.Literals(["git-diff", "buf-build", "buf-generate", "format"]),
  exitCode: Schema.Int,
}) {
  override get message(): string {
    return `${commands[this.stage]} failed with status ${this.exitCode}.`;
  }
}

// The proto tree from TrogonStack/trogonai at be7e8d943260db6aa6aa3c5d19c3cc67ad3a4490.
const protoTree = "8d0981d975d08f52ab6cf75c8426f431704fda45";
const schemas = [
  "google/rpc/status",
  "trogonai/decider/v1/decide_request",
  "trogonai/decider/v1/decide_response",
  "trogonai/scheduler/schedules/v1/remove_schedule",
  "trogonai/scheduler/schedules/queries/v1/get_schedule_request",
  "trogonai/scheduler/schedules/queries/v1/get_schedule_response",
  "trogonai/t3code/tasks/v1alpha1/create_task",
  "trogonai/t3code/tasks/v1alpha1/update_task",
  "trogonai/t3code/tasks/v1alpha1/enable_task",
  "trogonai/t3code/tasks/v1alpha1/disable_task",
  "trogonai/t3code/tasks/v1alpha1/remove_task",
  "trogonai/t3code/tasks/v1alpha1/bind_task_thread",
  "trogonai/t3code/tasks/v1alpha1/start_task_run",
  "trogonai/t3code/tasks/v1alpha1/finish_task_run",
  "trogonai/t3code/tasks/v1alpha1/skip_task_occurrence",
  "trogonai/t3code/tasks/queries/v1alpha1/get_task_request",
  "trogonai/t3code/tasks/queries/v1alpha1/get_task_response",
  "trogonai/t3code/tasks/queries/v1alpha1/list_tasks_request",
  "trogonai/t3code/tasks/queries/v1alpha1/list_tasks_response",
];

const template = JSON.stringify({
  version: "v2",
  plugins: [
    {
      local: "node_modules/.bin/protoc-gen-es",
      out: ".",
      include_imports: true,
      exclude_types: ["elixirpb", "buf.validate"],
      opt: ["target=ts", "import_extension=ts"],
    },
  ],
});

// protoc-gen-es writes enums, which `erasableSyntaxOnly` refuses.
const withoutEnums = (source: string) =>
  source.replace(/export enum (\w+) \{([^}]*)\}/g, (_, name: string, body: string) =>
    [
      `export const ${name} = {${body.replace(/ = /g, ": ")}} as const;`,
      `export type ${name} = (typeof ${name})[keyof typeof ${name}];`,
    ].join("\n"),
  );

export const generate = Effect.fn("generateProto")(function* (checkout: string) {
  const fs = yield* FileSystem.FileSystem;
  const path = yield* Path.Path;
  const spawner = yield* ChildProcessSpawner.ChildProcessSpawner;
  const cwd = path.resolve(checkout, "tsworkspace/packages/proto");
  const output = path.resolve(import.meta.dirname, "../src/_generated/proto");
  const temp = yield* fs.makeTempDirectoryScoped();
  const image = path.join(temp, "proto.bin");

  const tree = yield* spawner.string(
    ChildProcess.make("git", ["rev-parse", "HEAD:proto"], { cwd }),
  );
  if (tree.trim() !== protoTree) return yield* new SchemaRevisionMismatch();
  const run = Effect.fn("generateProto.run")(function* (
    stage: GenerationError["stage"],
    args: string[],
    dir: string,
  ) {
    const status = yield* spawner.exitCode(
      ChildProcess.make(commands[stage], args, { cwd: dir, stderr: "inherit" }),
    );
    if (status !== 0) return yield* new GenerationError({ stage, exitCode: status });
  });
  yield* run("git-diff", ["diff", "--quiet", "HEAD", "--", "../../../proto"], cwd);
  yield* run(
    "buf-build",
    [
      "exec",
      "--",
      "buf",
      "build",
      "../../../proto",
      "--as-file-descriptor-set",
      "--exclude-source-info",
      "--output",
      image,
    ],
    cwd,
  );
  yield* run(
    "buf-generate",
    [
      "exec",
      "--",
      "buf",
      "generate",
      image,
      "--template",
      template,
      "--output",
      temp,
      ...schemas.flatMap((name) => ["--path", `${name}.proto`]),
    ],
    cwd,
  );
  for (const file of yield* fs.readDirectory(temp, { recursive: true })) {
    if (!file.endsWith("_pb.ts")) continue;
    const source = yield* fs.readFileString(path.join(temp, file));
    const dest = path.join(output, file);
    yield* fs.makeDirectory(path.dirname(dest), { recursive: true });
    yield* fs.writeFileString(
      dest,
      withoutEnums(source)
        .replace(/^\/\/.*$|\/\*[\s\S]*?\*\//gm, "")
        .replace(/\n\s*\n/g, "\n"),
    );
  }
  yield* run("format", ["fmt", output], import.meta.dirname);
});

if (import.meta.main) {
  Command.make(
    "generate:proto",
    { checkout: Argument.String("trogonai-checkout") },
    ({ checkout }) => Effect.scoped(generate(checkout)),
  ).pipe(
    Command.run({ version: "1.0.0" }),
    Effect.provide(NodeServices.layer),
    NodeRuntime.runMain,
  );
}
