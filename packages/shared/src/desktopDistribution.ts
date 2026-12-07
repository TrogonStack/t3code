export interface DesktopFork {
  readonly id: string;
  readonly name: string;
  readonly bundleId: string;
  readonly repositoryUrl: string;
  readonly iconPath: string;
}

const desktopForks: ReadonlyArray<DesktopFork> = [
  {
    id: "trogonai",
    name: "TrogonAi Code Desktop",
    bundleId: "com.trogonai.desktop",
    repositoryUrl: "https://github.com/TrogonStack/t3code",
    iconPath: "assets/trogonai-desktop/icon.png",
  },
];

export function resolveDesktopFork(id: string | undefined): DesktopFork | undefined {
  return desktopForks.find((fork) => fork.id === id);
}

export const DESKTOP_FORK_BANNER_PREFIX = "/* T3CODE_DESKTOP_DISTRIBUTION=";

export function desktopForkBanner(fork: DesktopFork): string {
  return `${DESKTOP_FORK_BANNER_PREFIX}${fork.id} */`;
}

export function desktopForkDefines(fork: DesktopFork | undefined) {
  return { __T3CODE_DESKTOP_FORK__: JSON.stringify(fork) ?? "undefined" };
}

declare const __T3CODE_DESKTOP_FORK__: DesktopFork | undefined;

export const desktopFork =
  typeof __T3CODE_DESKTOP_FORK__ === "undefined" ? undefined : __T3CODE_DESKTOP_FORK__;

export const desktopProductName = desktopFork?.name ?? "T3 Code";
export const desktopRepositoryUrl =
  desktopFork?.repositoryUrl ?? "https://github.com/pingdotgg/t3code";
