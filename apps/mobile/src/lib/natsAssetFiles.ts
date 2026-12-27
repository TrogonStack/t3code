import { AssetFiles } from "@t3tools/client-runtime/state/assets";
import type { Directory } from "expo-file-system";
import * as Layer from "effect/Layer";

const folders = new Map<string, Directory>();
let cache: Promise<Directory> | undefined;
let sequence = 0;

// Signed URLs are not kept across launches, so neither are their files.
const emptyCache = async () => {
  const { Directory, Paths } = await import("expo-file-system");
  const directory = new Directory(Paths.cache, "t3-nats-assets");
  if (directory.exists) directory.delete();
  directory.create({ intermediates: true });
  return directory;
};

/** Keeps assets downloaded over a NATS route where images, video and web views can load them. */
export const layer = Layer.succeed(AssetFiles, {
  write: async ({ name, bytes }) => {
    const { Directory, File } = await import("expo-file-system");
    const folder = new Directory(await (cache ??= emptyCache()), String((sequence += 1)));
    folder.create();
    try {
      const file = new File(folder, name);
      file.create();
      await file.write(bytes);
      folders.set(file.uri, folder);
      return file.uri;
    } catch (error) {
      folder.delete();
      throw error;
    }
  },
  remove: (url) => {
    folders.get(url)?.delete();
    folders.delete(url);
  },
});
