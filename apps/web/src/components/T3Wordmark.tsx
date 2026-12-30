import type { SVGProps } from "react";

import { T3_WORDMARK_PATH } from "./t3WordmarkPath";

export function T3Wordmark(props: SVGProps<SVGSVGElement>) {
  if (__T3CODE_DESKTOP_FORK__) {
    return (
      <svg {...props} viewBox="0 0 100 100" xmlns="http://www.w3.org/2000/svg">
        <image href="/apple-touch-icon.png" width="100" height="100" />
      </svg>
    );
  }
  return (
    <svg {...props} viewBox="15.5309 37 94.3941 56.96" xmlns="http://www.w3.org/2000/svg">
      <path d={T3_WORDMARK_PATH} fill="currentColor" />
    </svg>
  );
}
