import { AssetFiles } from "@t3tools/client-runtime/state/assets";
import * as Base64 from "effect/encoding/Base64";
import * as Layer from "effect/Layer";

/** Keeps assets downloaded over a NATS route where images, video and frames can load them. */
export const layer = Layer.succeed(AssetFiles, {
  write: async ({ name, mimeType, bytes }) => {
    // Opened on its own, a blob SVG runs its scripts as this app. A data URL does not.
    const url =
      mimeType === "image/svg+xml"
        ? `data:${mimeType};base64,${Base64.encode(bytes)}`
        : URL.createObjectURL(new Blob([bytes], { type: mimeType }));
    // Views append revision queries, which only a fragment can take on these URLs.
    return `${url}#/${name}`;
  },
  remove: (url) => {
    if (url.startsWith("blob:")) URL.revokeObjectURL(url.split("#", 1)[0]!);
  },
});
