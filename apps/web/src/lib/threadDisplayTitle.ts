import { msg } from "gt-react";
import type { MessageResolver } from "../i18n/messages";

export function threadDisplayTitle(
  title: string,
  isCoordinator: boolean,
  resolve: MessageResolver,
): string {
  return isCoordinator && title === "Coordinator" ? resolve(msg("Coordinator")) : title;
}
