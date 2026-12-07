import { isTrogonDesktop } from "@t3tools/shared/desktopDistribution";
import { AppWindowIcon } from "lucide-react";
// The production icon, as GitHub shows the T3 Code app, whatever this build's channel.
import appIconUrl from "../../../../assets/prod/t3-black-web-apple-touch-180.png";

export function T3AppIcon(props: { readonly className?: string }) {
  if (isTrogonDesktop) return <AppWindowIcon aria-hidden className={props.className} />;
  return <img src={appIconUrl} alt="" className={props.className} />;
}
