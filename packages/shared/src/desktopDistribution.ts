declare const __TROGONAI_DESKTOP__: boolean;

export const TROGONAI_DESKTOP_BUNDLE_BANNER = "/* T3CODE_DESKTOP_DISTRIBUTION=trogonai */";

export const TROGONAI_DESKTOP = {
  name: "TrogonAI Desktop",
  bundleId: "com.trogonai.desktop",
  scheme: "trogonai-desktop",
} as const;

export const isTrogonDesktop = typeof __TROGONAI_DESKTOP__ !== "undefined" && __TROGONAI_DESKTOP__;

export const desktopScheme = isTrogonDesktop ? TROGONAI_DESKTOP.scheme : "t3code";

export const desktopProductName = isTrogonDesktop ? TROGONAI_DESKTOP.name : "T3 Code";

export function isDesktopLinkProtocol(protocol: string): boolean {
  return isTrogonDesktop
    ? protocol === `${desktopScheme}:` || protocol === `${desktopScheme}-dev:`
    : /^t3code(?:-[a-z]+)?:$/.test(protocol);
}
