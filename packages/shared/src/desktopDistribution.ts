export const forkBranding = {
  id: "trogonai",
  name: "TrogonAi Code Desktop",
  bundleId: "com.trogonai.code.desktop",
  repositoryUrl: "https://github.com/TrogonStack/t3code",
  releaseTagPrefix: "trogonai-code-desktop@v",
  iconPath: "assets/trogonai-desktop/icon.png",
} as const;

export function resolveDesktopFork(id: string | undefined) {
  return id === forkBranding.id ? forkBranding : undefined;
}

declare const __T3CODE_DESKTOP_FORK__: boolean;
export const desktopFork =
  typeof __T3CODE_DESKTOP_FORK__ !== "undefined" && __T3CODE_DESKTOP_FORK__
    ? forkBranding
    : undefined;
export const desktopProductName = desktopFork?.name ?? "T3 Code";
export const desktopRepositoryUrl =
  desktopFork?.repositoryUrl ?? "https://github.com/pingdotgg/t3code";
