import { useAtomValue } from "@effect/atom-react";
import { useNavigation } from "@react-navigation/native";
import { presentNatsStatus } from "@t3tools/client-runtime/nats-settings";
import { EnvironmentId } from "@t3tools/contracts/baseSchemas";
import * as AsyncResult from "effect/reactivity/AsyncResult";
import * as Atom from "effect/reactivity/Atom";
import { useMessages } from "gt-react-native";

import { ListRow } from "../../../components/ui/ListRow";
import { serverEnvironment } from "../../../state/server";
import { pushSettingsPage } from "../settings-navigation";

/** An environment is missing here until it answers: an older server never does. */
const natsStatusesAtom = Atom.family((ids: string) =>
  Atom.make(
    (get) =>
      new Map(
        ids
          .split(" ")
          .filter(Boolean)
          .flatMap((id) => {
            const environmentId = EnvironmentId.make(id);
            const result = get(serverEnvironment.natsStatusLive({ environmentId, input: {} }));
            return AsyncResult.isSuccess(result) ? [[environmentId, result.value] as const] : [];
          }),
      ),
  ),
);

/** The rows that open NATS settings, one per environment that has them. */
export function useNatsRows(
  environments: ReadonlyArray<{ readonly environmentId: EnvironmentId; readonly label: string }>,
) {
  const messages = useMessages();
  const navigation = useNavigation();
  const statuses = useAtomValue(
    natsStatusesAtom(environments.map(({ environmentId }) => environmentId).join(" ")),
  );
  return environments.flatMap(({ environmentId, label }) => {
    const status = statuses.get(environmentId);
    if (status === undefined) return [];
    return [
      <ListRow
        key={`nats:${environmentId}`}
        icon="arrow.left.arrow.right"
        label="NATS"
        {...(environments.length > 1 ? { description: label } : {})}
        detail={presentNatsStatus(status, messages).label}
        onPress={() => pushSettingsPage(navigation, "SettingsNats", { environmentId })}
      />,
    ];
  });
}
