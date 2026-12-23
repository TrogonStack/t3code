// oxlint-disable effecttsgo/node-builtin-import -- a codegen script that writes two files.
// Rebuilds resources/{preview,device}-stream.js from the React Native app's stream viewers.
// Usage: node generate-stream-scripts.mts [path to apps/mobile with dependencies installed]
import * as NodeFSP from "node:fs/promises";
import * as NodeModule from "node:module";
import * as NodePath from "node:path";
import * as NodeURL from "node:url";

const here = NodePath.dirname(NodeURL.fileURLToPath(import.meta.url));
const mobileRoot = NodePath.resolve(process.argv[2] ?? NodePath.join(here, "../../mobile"));
const manifest = NodeModule.findPackageJSON("vite-plus", NodePath.join(mobileRoot, "package.json"));
if (!manifest) throw new Error(`Install the dependencies of ${mobileRoot} first.`);
const entry = NodePath.join(NodePath.dirname(manifest), "dist/index.js");
const { build } = await import(NodeURL.pathToFileURL(entry).href);

for (const [feature, name] of [
  ["browser", "Preview"],
  ["devices", "Device"],
] as const) {
  const stem = `${name.toLowerCase()}-stream`;
  const result = await build({
    configFile: false,
    logLevel: "silent",
    root: mobileRoot,
    build: {
      write: false,
      target: "es2022",
      minify: true,
      lib: {
        entry: NodePath.join(mobileRoot, "src/features", feature, `${stem}.browser.ts`),
        name: `T3${name}Stream`,
        formats: ["iife"],
      },
    },
  });
  const chunk = [result]
    .flat()
    .flatMap((bundle) => bundle.output ?? [])
    .find((output) => output.type === "chunk");
  if (!chunk) throw new Error(`${name} build did not emit a script.`);
  await NodeFSP.writeFile(NodePath.join(here, "../resources", `${stem}.js`), chunk.code);
}
