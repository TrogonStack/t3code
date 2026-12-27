// React Native has no `crypto`, which @noble needs for the keys of a NATS tunnel. Only what is backed
// by the system's random source is there, so code that looks for `subtle` still finds none.
import { getRandomValues, randomUUID } from "expo-crypto";

if (globalThis.crypto === undefined) {
  Object.defineProperty(globalThis, "crypto", {
    configurable: true,
    value: { getRandomValues, randomUUID },
  });
}
