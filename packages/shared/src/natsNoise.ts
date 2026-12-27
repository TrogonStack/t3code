import { chacha20poly1305 } from "@noble/ciphers/chacha.js";
import { x25519 } from "@noble/curves/ed25519.js";
import { hkdf } from "@noble/hashes/hkdf.js";
import { sha256 } from "@noble/hashes/sha2.js";
import { concatBytes, utf8ToBytes } from "@noble/hashes/utils.js";

// The Noise handshake NK, as https://noiseprotocol.org/noise.html describes it: the device knows the
// host's key beforehand, and each side adds one that is used once. The spec's names are in brackets.
const PROTOCOL_NAME = utf8ToBytes("Noise_NK_25519_ChaChaPoly_SHA256");
const KEY_BYTES = 32;
const EMPTY = new Uint8Array(0);

export const NOISE_TAG_BYTES = 16;

/** One key per direction, each for up to 2^32 messages that are numbered from zero. */
export interface NoiseKeys {
  readonly send: Uint8Array;
  readonly receive: Uint8Array;
}

export interface NoiseKeyPair {
  readonly secretKey: Uint8Array;
  readonly publicKey: Uint8Array;
}

/** `secretKey` is any 32 random bytes. */
export const noiseKeyPair = (secretKey = x25519.utils.randomPrivateKey()): NoiseKeyPair => ({
  secretKey,
  publicKey: x25519.getPublicKey(secretKey),
});

const nonceOf = (sequence: number): Uint8Array => {
  const nonce = new Uint8Array(12);
  new DataView(nonce.buffer).setUint32(4, sequence, true);
  return nonce;
};

/** Writes into `output` when given one, which may hold the plaintext already. */
export const noiseSeal = (
  key: Uint8Array,
  sequence: number,
  plaintext: Uint8Array,
  associated: Uint8Array = EMPTY,
  output?: Uint8Array,
): Uint8Array => chacha20poly1305(key, nonceOf(sequence), associated).encrypt(plaintext, output);

/** Null when it was not sealed with this key, sequence and associated data. */
export const noiseOpen = (
  key: Uint8Array,
  sequence: number,
  sealed: Uint8Array,
  associated: Uint8Array = EMPTY,
): Uint8Array | null => {
  try {
    return chacha20poly1305(key, nonceOf(sequence), associated).decrypt(sealed);
  } catch {
    return null;
  }
};

/** [HKDF] */
const derive = (chain: Uint8Array, input: Uint8Array): readonly [Uint8Array, Uint8Array] => {
  const derived = hkdf(sha256, input, chain, undefined, 2 * KEY_BYTES);
  return [derived.slice(0, KEY_BYTES), derived.slice(KEY_BYTES)];
};

/** [MixHash] */
const mix = (hash: Uint8Array, data: Uint8Array): Uint8Array => sha256(concatBytes(hash, data));

const startHash = (prologue: Uint8Array, hostKey: Uint8Array): Uint8Array =>
  mix(mix(PROTOCOL_NAME, prologue), hostKey);

export interface NoiseGreeting {
  readonly message: Uint8Array;
  /** Null when the answer is not from the holder of the host's key, or not to this greeting. */
  readonly finish: (
    answer: Uint8Array,
  ) => { readonly payload: Uint8Array; readonly keys: NoiseKeys } | null;
}

/** The device's side. Both sides must give the same `prologue`. Throws on an unusable `hostKey`. */
export const noiseGreet = (input: {
  readonly hostKey: Uint8Array;
  readonly prologue: Uint8Array;
  readonly payload?: Uint8Array;
  readonly ephemeral?: NoiseKeyPair;
}): NoiseGreeting => {
  const { hostKey, prologue, payload = EMPTY, ephemeral = noiseKeyPair() } = input;
  const greetedHash = mix(startHash(prologue, hostKey), ephemeral.publicKey);
  const [chain, key] = derive(
    PROTOCOL_NAME,
    x25519.getSharedSecret(ephemeral.secretKey, hostKey), // [es]
  );
  const sealed = noiseSeal(key, 0, payload, greetedHash);
  return {
    message: concatBytes(ephemeral.publicKey, sealed),
    finish: (answer) => {
      try {
        const answerKey = answer.subarray(0, KEY_BYTES);
        const [lastChain, answerCipher] = derive(
          chain,
          x25519.getSharedSecret(ephemeral.secretKey, answerKey), // [ee]
        );
        const opened = noiseOpen(
          answerCipher,
          0,
          answer.subarray(KEY_BYTES),
          mix(mix(greetedHash, sealed), answerKey),
        );
        const [send, receive] = derive(lastChain, EMPTY);
        return opened && { payload: opened, keys: { send, receive } };
      } catch {
        return null;
      }
    },
  };
};

/** The host's side. Null when the greeting is not for this host's key, or for another prologue. */
export const noiseAnswer = (input: {
  readonly host: NoiseKeyPair;
  readonly prologue: Uint8Array;
  readonly greeting: Uint8Array;
  readonly payload: Uint8Array;
  readonly ephemeral?: NoiseKeyPair;
}): { readonly message: Uint8Array; readonly keys: NoiseKeys } | null => {
  try {
    const { host, prologue, greeting, payload } = input;
    const greetingKey = greeting.subarray(0, KEY_BYTES);
    const sealed = greeting.subarray(KEY_BYTES);
    const greetedHash = mix(startHash(prologue, host.publicKey), greetingKey);
    const [chain, key] = derive(
      PROTOCOL_NAME,
      x25519.getSharedSecret(host.secretKey, greetingKey), // [es]
    );
    if (noiseOpen(key, 0, sealed, greetedHash) === null) return null;
    const ephemeral = input.ephemeral ?? noiseKeyPair();
    const [lastChain, answerCipher] = derive(
      chain,
      x25519.getSharedSecret(ephemeral.secretKey, greetingKey), // [ee]
    );
    const answer = noiseSeal(
      answerCipher,
      0,
      payload,
      mix(mix(greetedHash, sealed), ephemeral.publicKey),
    );
    const [receive, send] = derive(lastChain, EMPTY);
    return { message: concatBytes(ephemeral.publicKey, answer), keys: { send, receive } };
  } catch {
    return null;
  }
};
