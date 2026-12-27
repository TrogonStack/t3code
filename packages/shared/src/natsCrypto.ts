import { chacha20poly1305 } from "@noble/ciphers/chacha.js";
import { x25519 } from "@noble/curves/ed25519.js";
import { concatBytes, hexToBytes } from "@noble/hashes/utils.js";

export const TAG_BYTES = 16;

// Browsers and phones have neither, or only as promises, which would let frames overtake each other.
const native = globalThis.process?.getBuiltinModule?.("node:crypto");
const CIPHER = "chacha20-poly1305";
// Electron's own build of Node has the key exchange, but not the cipher.
const nativeCipher = native?.getCipherInfo(CIPHER) === undefined ? undefined : native;

// What comes before the 32 bytes of an X25519 key in the only format every version of Node reads.
const SECRET_KEY_PREFIX = hexToBytes("302e020100300506032b656e04220420");
const PUBLIC_KEY_PREFIX = hexToBytes("302a300506032b656e032100");

// Not a `Buffer`, whose `slice` shares memory where that of every other `Uint8Array` copies.
const bytesOf = ({ buffer, byteOffset, byteLength }: Uint8Array): Uint8Array =>
  new Uint8Array(buffer, byteOffset, byteLength);

const nativeSecretKey = (crypto: NonNullable<typeof native>, secretKey: Uint8Array) =>
  crypto.createPrivateKey({
    key: Buffer.from(concatBytes(SECRET_KEY_PREFIX, secretKey)),
    format: "der",
    type: "pkcs8",
  });

const nativePublicKey = (crypto: NonNullable<typeof native>, key: Uint8Array) =>
  crypto.createPublicKey({
    key: Buffer.from(concatBytes(PUBLIC_KEY_PREFIX, key)),
    format: "der",
    type: "spki",
  });

export const randomSecretKey = (): Uint8Array => x25519.utils.randomPrivateKey();

export const publicKeyOf = (secretKey: Uint8Array): Uint8Array =>
  native === undefined
    ? x25519.getPublicKey(secretKey)
    : bytesOf(
        native
          .createPublicKey(nativeSecretKey(native, secretKey))
          .export({ format: "der", type: "spki" })
          .subarray(PUBLIC_KEY_PREFIX.byteLength),
      );

/** Throws on a public key that would make the secret the same for everyone. */
export const sharedSecret = (secretKey: Uint8Array, publicKey: Uint8Array): Uint8Array =>
  native === undefined
    ? x25519.getSharedSecret(secretKey, publicKey)
    : bytesOf(
        native.diffieHellman({
          privateKey: nativeSecretKey(native, secretKey),
          publicKey: nativePublicKey(native, publicKey),
        }),
      );

/** Writes into `output` when given one, which may hold the plaintext already. */
export const seal = (
  key: Uint8Array,
  nonce: Uint8Array,
  plaintext: Uint8Array,
  associated: Uint8Array,
  output: Uint8Array = new Uint8Array(plaintext.byteLength + TAG_BYTES),
): Uint8Array => {
  if (nativeCipher === undefined) {
    return chacha20poly1305(key, nonce, associated).encrypt(plaintext, output);
  }
  const cipher = nativeCipher.createCipheriv(CIPHER, key, nonce, { authTagLength: TAG_BYTES });
  cipher.setAAD(associated, { plaintextLength: plaintext.byteLength });
  output.set(cipher.update(plaintext));
  cipher.final();
  output.set(cipher.getAuthTag(), plaintext.byteLength);
  return output;
};

/** Throws when it was not sealed with this key, nonce and associated data. */
export const open = (
  key: Uint8Array,
  nonce: Uint8Array,
  sealed: Uint8Array,
  associated: Uint8Array,
): Uint8Array => {
  if (nativeCipher === undefined) return chacha20poly1305(key, nonce, associated).decrypt(sealed);
  const decipher = nativeCipher.createDecipheriv(CIPHER, key, nonce, { authTagLength: TAG_BYTES });
  const plaintextLength = sealed.byteLength - TAG_BYTES;
  if (plaintextLength < 0) throw new Error("Too short to have been sealed.");
  decipher.setAAD(associated, { plaintextLength });
  decipher.setAuthTag(sealed.subarray(plaintextLength));
  const plaintext = decipher.update(sealed.subarray(0, plaintextLength));
  // Throws on a wrong tag, so nothing unproven is returned.
  decipher.final();
  return bytesOf(plaintext);
};
