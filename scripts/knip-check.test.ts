// @effect-diagnostics nodeBuiltinImport:off - Runs the real Knip CLI against a disposable on-disk project.
import * as NodeChildProcess from "node:child_process";
import * as NodeFS from "node:fs";
import * as NodePath from "node:path";
import * as NodeProcess from "node:process";
import { expect, it } from "vite-plus/test";

it.each([
  {
    change: "a new file takes over an import",
    initialShape: undefined,
    initialStatus: 0,
    changedShape: `export type Shape = { id: number };`,
    changedStatus: 1,
  },
  {
    change: "an imported type changes",
    initialShape: `export type Shape = { id: number };`,
    initialStatus: 1,
    changedShape: `import * as S from "effect/Schema"; export type Shape = typeof S.Number;`,
    changedStatus: 0,
  },
])(
  "agrees with an uncached run after $change",
  ({ initialShape, initialStatus, changedShape, changedStatus }) => {
    // Keeping the disposable project here gives it the same Effect installation as the scripts.
    const cwd = NodeFS.mkdtempSync(NodePath.join(import.meta.dirname, ".knip-test-"));
    const write = (file: string, content: string) => {
      NodeFS.mkdirSync(NodePath.dirname(NodePath.join(cwd, file)), { recursive: true });
      NodeFS.writeFileSync(NodePath.join(cwd, file), content);
    };
    const run = () => {
      const result = NodeChildProcess.spawnSync(
        NodeProcess.execPath,
        [NodePath.join(import.meta.dirname, "knip-check.ts"), "--cwd", cwd],
        { encoding: "utf8" },
      );
      return { status: result.status, output: result.stdout + result.stderr };
    };
    const uncached = () => {
      NodeFS.rmSync(NodePath.join(cwd, "node_modules"), { recursive: true, force: true });
      return run();
    };
    try {
      write("package.json", JSON.stringify({ private: true, workspaces: ["apps/*"] }));
      write(
        "knip.json",
        JSON.stringify({
          // As in knip.jsonc.
          rules: { types: "off", nsTypes: "off" },
          workspaces: { "apps/web": { entry: ["main.ts"], project: ["**/*.ts"] } },
        }),
      );
      write(
        "apps/web/package.json",
        JSON.stringify({ name: "web", type: "module", dependencies: { effect: "*" } }),
      );
      write(
        "apps/web/tsconfig.json",
        JSON.stringify({ compilerOptions: { module: "ESNext", moduleResolution: "Bundler" } }),
      );
      write(
        "apps/web/main.ts",
        `
      import "./entry";
      const kept: import("./shape/index").Shape | undefined = undefined;
      console.log(kept);
    `,
      );
      write(
        "apps/web/entry.ts",
        `export const Value = null as unknown as import("./shape").Shape;`,
      );
      write(
        "apps/web/shape/index.ts",
        `import * as S from "effect/Schema"; export type Shape = typeof S.String;`,
      );
      if (initialShape !== undefined) write("apps/web/shape.ts", initialShape);
      const first = run();
      expect(first.status, first.output).toBe(initialStatus);
      const cache = NodePath.join(cwd, "node_modules/.cache/knip-check");
      expect(NodeFS.existsSync(NodePath.join(cache, "fingerprint"))).toBe(true);
      expect(NodeFS.existsSync(NodePath.join(cache, "schemas.json"))).toBe(true);
      expect(run()).toEqual(first);

      write("apps/web/shape.ts", changedShape);
      const changed = run();
      expect(changed.status, changed.output).toBe(changedStatus);
      if (changedStatus === 1) expect(changed.output).toContain("Value");
      expect(changed.output).not.toContain("shape.ts");
      expect(changed).toEqual(uncached());
    } finally {
      NodeFS.rmSync(cwd, { recursive: true, force: true });
    }
  },
);
