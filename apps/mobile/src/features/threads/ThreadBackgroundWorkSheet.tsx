import { useAtomValue } from "@effect/atom-react";
import { StackActions, useNavigation, type StaticScreenProps } from "@react-navigation/native";
import { scopeThreadRef } from "@t3tools/client-runtime/environment";
import {
  delegatedTaskEvidence,
  delegatedTaskRecencyText,
  delegatedTaskStateText,
  findDelegatedTaskRow,
  type DelegatedTaskEvidence,
} from "@t3tools/client-runtime/state/delegated-task-evidence";
import {
  presentPendingBackgroundWork,
  type PendingBackgroundWorkItem,
} from "@t3tools/client-runtime/state/thread-execution";
import {
  subagentThreadTarget,
  type SubagentThreadTarget,
} from "@t3tools/client-runtime/state/thread-subagents";
import type { EnvironmentId, ThreadId, TurnItemId } from "@t3tools/contracts";
import * as Haptics from "expo-haptics";
import { msg, T, useGT, useMessages } from "gt-react-native";
import { useState } from "react";
import { Pressable, ScrollView, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";

import { SheetHeader } from "../../components/ui/SheetHeader";
import { SymbolView } from "../../components/ui/AppSymbol";
import { AppText as Text } from "../../components/ui/AppText";
import { ScreenContent } from "../../components/ui/ScreenContent";
import { useLinkedThreadReach } from "../../state/linkedThread";
import { environmentThreadDetails, environmentThreadShells } from "../../state/threads";
import { useAppearancePreferences } from "../settings/appearance/AppearancePreferencesProvider";
import { ThreadCommandOutput, useCommandOutputStreaming } from "./thread-command-output";
import { useVisibleSecondClock } from "./use-visible-second-clock";
import { useOpenLinkedThreadRead } from "./useOpenLinkedThread";

const KIND_LABELS = {
  subagent: msg("Subagent"),
  command: msg({ context: "noun, a running shell command" })`Command`,
  monitor: msg({ context: "noun, a background watcher task" })`Monitor`,
  background_task: msg("Background task"),
} as const;

type BackgroundWorkTarget = { readonly environmentId: EnvironmentId; readonly threadId: ThreadId };

export function ThreadBackgroundWorkSheet({ route }: StaticScreenProps<BackgroundWorkTarget>) {
  const navigation = useNavigation();
  const openLinkedRead = useOpenLinkedThreadRead();
  const insets = useSafeAreaInsets();
  const gt = useGT();
  const m = useMessages();
  const target = route.params;
  const threadRef = scopeThreadRef(target.environmentId, target.threadId);
  const thread = useAtomValue(environmentThreadShells.threadShellAtom(threadRef));
  const detail = useAtomValue(environmentThreadDetails.threadAtom(threadRef));
  const pendingTasks = thread?.pendingBackgroundTasks ?? [];
  const turnItems = detail?.projection.turnItems ?? [];
  const subagents = detail?.projection.subagents ?? [];
  const presentation = presentPendingBackgroundWork(pendingTasks, m);
  const rows = (presentation?.items ?? []).map((item) => {
    const pending = pendingTasks.find((candidate) => candidate.taskId === item.taskId);
    const itemKey = pending?.nativeItemId ?? item.taskId;
    const turnItem = turnItems.findLast((candidate) =>
      pending?.itemId === undefined
        ? (candidate.nativeItemRef?.nativeId || candidate.id) === itemKey
        : candidate.id === pending.itemId,
    );
    const remoteChild =
      item.kind === "subagent" && turnItem?.type === "subagent" ? turnItem.remoteChild : undefined;
    const execution = turnItem?.type === "command_execution" ? turnItem : undefined;
    const outputItemId = pending?.itemId ?? execution?.id;
    const evidence = delegatedTaskEvidence(
      findDelegatedTaskRow(subagents, {
        subagentId: turnItem?.type === "subagent" ? turnItem.subagentId : undefined,
        childThreadId: item.childThreadId,
      }),
    );
    return {
      item,
      evidence,
      childThreadId: item.childThreadId ?? null,
      remoteChild,
      command: pending?.command ?? execution?.input ?? null,
      output:
        outputItemId !== undefined && turnItem?.status === "running"
          ? {
              itemId: outputItemId,
              threadId: pending?.sourceThreadId ?? turnItem.threadId ?? target.threadId,
            }
          : null,
    };
  });
  const nowMs = useVisibleSecondClock(rows.some((row) => row.evidence !== null));
  const reach = useLinkedThreadReach(target.environmentId, rows);
  const openThread = (child: SubagentThreadTarget, title: string) => {
    void Haptics.selectionAsync();
    if (child.linked !== undefined) {
      openLinkedRead(child, child.linked, title, { source: target, replace: true });
      return;
    }
    // A thread replaces the leaf sheet so workspace back navigation still works.
    navigation.dispatch(
      StackActions.replace("Thread", {
        environmentId: child.environmentId,
        threadId: child.threadId,
      }),
    );
  };
  const content = (
    <ScrollView
      nestedScrollEnabled
      className="flex-1"
      contentInsetAdjustmentBehavior="automatic"
      contentContainerClassName="px-5 pb-6"
      contentContainerStyle={{ paddingBottom: Math.max(insets.bottom, 16) + 8 }}
    >
      {presentation === null ? (
        <Text className="pt-6 text-center text-sm text-foreground-muted">
          <T>Nothing running in the background.</T>
        </Text>
      ) : (
        rows.map((row) => {
          const { item } = row;
          const openTarget =
            item.kind === "subagent"
              ? subagentThreadTarget(row, target.environmentId, reach.ownConnection, reach.isLinked)
              : null;
          return (
            <BackgroundWorkRow
              key={item.taskId}
              item={item}
              command={row.command}
              evidence={row.evidence}
              nowMs={nowMs}
              output={row.output}
              environmentId={target.environmentId}
              openTarget={openTarget}
              onOpen={openThread}
            />
          );
        })
      )}
    </ScrollView>
  );
  return (
    <View collapsable={false} className="flex-1 bg-sheet">
      <SheetHeader title={gt`Background work`} onClose={() => navigation.goBack()} />
      <ScreenContent>{content}</ScreenContent>
    </View>
  );
}

function BackgroundWorkRow(props: {
  readonly item: PendingBackgroundWorkItem;
  readonly command: string | null;
  readonly evidence: DelegatedTaskEvidence | null;
  readonly nowMs: number;
  readonly output: { readonly itemId: TurnItemId; readonly threadId: ThreadId } | null;
  readonly environmentId: EnvironmentId;
  readonly openTarget: SubagentThreadTarget | null;
  readonly onOpen: (child: SubagentThreadTarget, title: string) => void;
}) {
  const { item, openTarget, command, output, evidence, nowMs } = props;
  const gt = useGT();
  const m = useMessages();
  const [expanded, setExpanded] = useState(false);
  const { themeAppearance } = useAppearancePreferences();
  const streamsOutput = useCommandOutputStreaming(props.environmentId);
  const expandableOutput = openTarget === null && streamsOutput ? output : null;
  const row = (
    <View className="flex-row items-center gap-3 border-b border-border py-3.5">
      <SymbolView
        name={
          item.kind === "subagent" ? "person.2" : item.kind === "monitor" ? "clock" : "terminal"
        }
        size={15}
        tintColorClassName="accent-foreground-muted"
        type="monochrome"
      />
      <View className="min-w-0 flex-1">
        <Text className="font-t3-medium text-sm text-foreground">{item.label}</Text>
        {command !== null && command.trim() !== item.label ? (
          <Text selectable className="mt-1 font-mono text-2xs leading-normal text-foreground">
            {command}
          </Text>
        ) : null}
        <Text className="text-xs text-foreground-muted">{m(KIND_LABELS[item.kind])}</Text>
        {evidence === null ? null : (
          <Text
            className={
              evidence.state === "quiet"
                ? "text-xs text-warning-foreground"
                : "text-xs text-foreground-muted"
            }
          >
            {delegatedTaskStateText(evidence, m)}
            {evidence.label ? `: ${evidence.label}` : ""}
            {" · "}
            {delegatedTaskRecencyText(evidence, nowMs, m)}
          </Text>
        )}
      </View>
      {openTarget !== null || expandableOutput !== null ? (
        <SymbolView
          name={openTarget === null && expanded ? "chevron.down" : "chevron.right"}
          size={12}
          tintColorClassName="accent-icon-subtle"
        />
      ) : null}
    </View>
  );
  if (expandableOutput !== null) {
    return (
      <View>
        <Pressable
          accessibilityRole="button"
          accessibilityState={{ expanded }}
          accessibilityLabel={
            expanded
              ? gt`Hide output of ${{ label: item.label }}`
              : gt`Show output of ${{ label: item.label }}`
          }
          onPress={() => setExpanded((value) => !value)}
          className="active:opacity-70"
        >
          {row}
        </Pressable>
        {expanded ? (
          <ThreadCommandOutput
            environmentId={props.environmentId}
            threadId={expandableOutput.threadId}
            itemId={expandableOutput.itemId}
            themeAppearance={themeAppearance}
          />
        ) : null}
      </View>
    );
  }
  return openTarget === null ? (
    <View accessible>{row}</View>
  ) : (
    <Pressable
      accessibilityRole="link"
      accessibilityLabel={gt`Open subagent ${{ label: item.label }}`}
      onPress={() => props.onOpen(openTarget, item.label)}
      className="active:opacity-70"
    >
      {row}
    </Pressable>
  );
}
