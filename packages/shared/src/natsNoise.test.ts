import { bytesToHex, hexToBytes } from "@noble/hashes/utils.js";
import { afterEach, expect, it, vi } from "vite-plus/test";

afterEach(() => {
  vi.restoreAllMocks();
  vi.resetModules();
});

const loadNoise = (runtime: "Node" | "a browser") => {
  vi.restoreAllMocks();
  vi.resetModules();
  if (runtime === "a browser") vi.spyOn(process, "getBuiltinModule").mockReturnValue(undefined);
  return import("./natsNoise.ts");
};

it.each([
  ["Node", "a browser"],
  ["a browser", "Node"],
] as const)("%s opens only what %s sealed", async (reader, writer) => {
  const { noiseSeal } = await loadNoise(writer);
  const { noiseOpen } = await loadNoise(reader);
  const key = new Uint8Array(32).fill(7);
  for (const size of [0, 1, 64, 65, 70_000]) {
    const plaintext = new Uint8Array(size).fill(3);
    const sealed = noiseSeal(key, 2 ** 32 - 1, plaintext);
    expect(noiseOpen(key, 2 ** 32 - 1, sealed)).toEqual(plaintext);
    expect(noiseOpen(key, 0, sealed)).toBeNull();
    expect(noiseOpen(key, 2 ** 32 - 1, sealed.subarray(1))).toBeNull();
    sealed[size] = sealed[size]! ^ 1;
    expect(noiseOpen(key, 2 ** 32 - 1, sealed)).toBeNull();
  }
  expect(noiseOpen(key, 0, new Uint8Array(15))).toBeNull();
});

it.each(["Node", "a browser"] as const)("follows the published vector in %s", async (runtime) => {
  const { noiseAnswer, noiseGreet, noiseKeyPair, noiseSeal } = await loadNoise(runtime);
  const prologue = hexToBytes("4a6f686e2047616c74");
  const host = noiseKeyPair(
    hexToBytes("4a3acbfdb163dec651dfa3194dece676d437029c62a408b4c5ea9114246e4893"),
  );
  const greeting = noiseGreet({
    hostKey: host.publicKey,
    prologue,
    payload: hexToBytes("4c756477696720766f6e204d69736573"),
    ephemeral: noiseKeyPair(
      hexToBytes("893e28b9dc6ca8d611ab664754b8ceb7bac5117349a4439a6b0569da977c464a"),
    ),
  });
  expect(bytesToHex(greeting.message)).toBe(
    "ca35def5ae56cec33dc2036731ab14896bc4c75dbb07a61f879f8e3afa4c79448134d00711fdb390a0d178fa008f6d47d2891e5ea18ae136c3b4c23ac384efb0",
  );
  const payload = hexToBytes("4d757272617920526f746862617264");
  const answer = noiseAnswer({
    host,
    prologue,
    greeting: greeting.message,
    payload,
    ephemeral: noiseKeyPair(
      hexToBytes("bbdb4cdbd309f1a1f2e1456967fe288cadd6f712d65dc7b7793d5e63da6b375b"),
    ),
  })!;
  expect(bytesToHex(answer.message)).toBe(
    "95ebc60d2b1fa672c1f46a8aa265ef51bfe38e7ccb39ec5be34069f1448088438ea16e3701bc0d77744f117bee22451c9afa7f4cdbbcff00c04a8ee0913c88",
  );
  const finished = greeting.finish(answer.message)!;
  expect(finished.payload).toEqual(payload);
  expect(finished.keys).toEqual({ send: answer.keys.receive, receive: answer.keys.send });
  const sealed = (key: Uint8Array, sequence: number, plaintext: string) =>
    bytesToHex(noiseSeal(key, sequence, hexToBytes(plaintext)));
  expect(sealed(finished.keys.send, 0, "462e20412e20486179656b")).toBe(
    "a62de29ce27cb80245d440d986ed816c156e9d757d7008df2198b0",
  );
  expect(sealed(finished.keys.receive, 0, "4361726c204d656e676572")).toBe(
    "174a35f11c689f4530d7208618e0564ae12f2f50ba8eb4df5382ff",
  );
  expect(sealed(finished.keys.send, 1, "4a65616e2d426170746973746520536179")).toBe(
    "337e475ebb8eae60f91974c4e455a5af38d1d8628d1803b160d60442874b0a1777",
  );
  // A greeting whose key would give every host the same secret.
  expect(noiseAnswer({ host, prologue, greeting: new Uint8Array(48), payload })).toBeNull();
});
