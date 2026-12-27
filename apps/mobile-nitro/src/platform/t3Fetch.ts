import { makeT3Fetch } from "@t3tools/shared/transport";

import { platformFetch } from "./globals.ts";

/** Nitro UI's own `fetch`: in the dev bundle another module replaces the global one. */
export const t3Fetch = makeT3Fetch(platformFetch);
