import * as NodeURL from "node:url";
import type { DesktopFork } from "@t3tools/shared/desktopDistribution";
import type { Plugin } from "vite-plus";
import { encodePngIco } from "./icon-export.ts";

export function forkDesktopWebIcons(fork: DesktopFork): Plugin {
  return {
    name: "fork-desktop-web-icons",
    apply: "build",
    async generateBundle() {
      const { default: sharp } = await import("sharp");
      const icon = NodeURL.fileURLToPath(
        new URL(fork.iconPath, new URL("../../", import.meta.url)),
      );
      const sizes = [
        ["favicon-16x16.png", 16],
        ["favicon-32x32.png", 32],
        ["apple-touch-icon.png", 180],
        ["icon-192x192.png", 192],
        ["icon-512x512.png", 512],
      ] as const;
      for (const [fileName, size] of sizes) {
        const source = await sharp(icon).resize(size, size).png().toBuffer();
        this.emitFile({ type: "asset", fileName, source });
      }
      const contents = await sharp(icon).resize(48, 48).png().toBuffer();
      this.emitFile({
        type: "asset",
        fileName: "favicon.ico",
        source: encodePngIco([{ size: 48, contents }]),
      });
      const manifest = JSON.parse(
        await this.fs.readFile(
          NodeURL.fileURLToPath(
            new URL("../../apps/web/public/manifest.webmanifest", import.meta.url),
          ),
          { encoding: "utf8" },
        ),
      );
      this.emitFile({
        type: "asset",
        fileName: "manifest.webmanifest",
        source: JSON.stringify({
          ...manifest,
          name: fork.name,
          short_name: fork.name,
          t3codeDesktopDistribution: fork.id,
        }),
      });
    },
  };
}
