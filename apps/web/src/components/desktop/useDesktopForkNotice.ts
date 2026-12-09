import { desktopFork } from "@t3tools/shared/desktopDistribution";
import { useGT } from "gt-react";

export function useDesktopForkNotice() {
  const gt = useGT();
  return (
    desktopFork && {
      name: desktopFork.name,
      disclosure: gt`Unofficial fork of T3 Code, independently maintained. T3 Tools, Inc. has no affiliation with this project and does not endorse it.`,
    }
  );
}
