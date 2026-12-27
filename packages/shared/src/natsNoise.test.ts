import { bytesToHex, hexToBytes } from "@noble/hashes/utils.js";
import { expect, it } from "vite-plus/test";

import { noiseAnswer, noiseGreet, noiseKeyPair, noiseSeal } from "./natsNoise.ts";

it("agrees with the published test vector for Noise_NK_25519_ChaChaPoly_SHA256", () => {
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
});
