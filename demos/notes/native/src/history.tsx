import { api } from "$convex/_generated/api";
import type { Id } from "$convex/_generated/dataModel";
import * as Haptics from "expo-haptics";
import { useMutation, usePaginatedQuery, useQuery } from "convex/react";
import { useState } from "react";
import { StyleSheet, Text, View, type LayoutChangeEvent } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";

import { named } from "./commands";
import { navigator } from "./client";
import { decodeFailure, type Failure } from "./failure";
import { what, why, type Revision } from "./refusal";
import { Sheet } from "./screens";
import { corner, ios, palettes, space, text, useScheme, type Palette } from "./theme";
import { Kept } from "./blocks";
import { Banner, Button, Empty, Loading } from "./ui";
import { ago, dayOf, opening } from "./when";

import { readable } from "../../lib/workspace";

type Step = { kind: "idle" } | { kind: "busy" } | { kind: "failed"; failure: Failure };

/** The title a revision kept, when its value names one in words. */
function titled(revision: Revision): string | undefined {
  const value: unknown = revision.value;
  if (typeof value !== "object" || value === null) return undefined;
  const sealed = "sealed" in value ? value.sealed : undefined;
  const title = "title" in value && typeof value.title === "string" ? value.title : "";
  return (
    readable(
      title,
      typeof sealed === "string" || sealed instanceof ArrayBuffer ? sealed : undefined,
    ) || undefined
  );
}

/**
 * A page's history (§8.2 History): the page as each revision kept it, and a strip of its
 * revisions, oldest to newest, to drag along: its saved versions and every write of it the
 * deployment refused, which stays here, never lost (Principle 5). iOS: a full sheet with Done.
 * Android: the same strip in a full-screen dialog.
 */
export function HistorySheet({
  screen,
  space,
  page,
}: {
  screen: string;
  space: Id<"spaces">;
  page: Id<"pages">;
}) {
  const styles = sheets[useScheme()];
  const held = useQuery(api.spaces.get, { id: space });
  const read = useQuery(api.pages.get, { id: page });
  const revisions = usePaginatedQuery(api.rev.list, { id: page }, { initialNumItems: 32 });
  const save = useMutation(api.rev.create);
  const restore = useMutation(api.rev.restore);
  const [chosen, setChosen] = useState<string | null>(null);
  const [step, setStep] = useState<Step>({ kind: "idle" });
  const editor = held !== undefined && held.member.role !== "viewer";
  const oldest = [...revisions.results].reverse();
  const shown = oldest.find((revision) => revision.revId === chosen) ?? oldest.at(-1);
  const run = (work: Promise<unknown>, after?: () => void) => {
    setStep({ kind: "busy" });
    work.then(
      () => {
        setStep({ kind: "idle" });
        after?.();
      },
      (error: unknown) => setStep({ kind: "failed", failure: decodeFailure(error) }),
    );
  };
  const current = read === undefined || read === null ? "" : named(read.page);
  const now = Date.now();
  const footer =
    revisions.status === "LoadingFirstPage" || shown === undefined ? null : (
      <Strip
        busy={step.kind === "busy"}
        chosen={shown}
        editor={editor}
        now={now}
        onChoose={(revision) => setChosen(revision.revId)}
        onRestore={() =>
          run(restore({ id: page, revId: shown.revId }), () => navigator.dismissed(screen))
        }
        revisions={oldest}
      />
    );
  return (
    <Sheet detents={[1]} done footer={footer} full screen={screen} title="History">
      {step.kind === "failed" ? <Banner failure={step.failure} /> : null}
      {revisions.status === "LoadingFirstPage" ? (
        <Loading />
      ) : shown === undefined ? (
        <Empty
          body="A saved version keeps the page as it is now. Any edit the server doesn’t accept is kept here too."
          title="No history yet"
        >
          {editor ? (
            <Button
              busy={step.kind === "busy"}
              label="Save a version"
              onPress={() => run(save({ id: page }))}
            />
          ) : null}
        </Empty>
      ) : (
        <View style={styles.page}>
          <Text style={[text.page, styles.ink]}>
            {shown.deleted ? current : (titled(shown) ?? current)}
          </Text>
          <Text style={[text.footnote, styles.muted, styles.meta]}>
            {opening(ago(shown.createdAt, now))}
          </Text>
          {editor ? (
            <View style={styles.save}>
              <Button
                busy={step.kind === "busy"}
                kind={ios ? "secondary" : "tonal"}
                label="Save a version now"
                onPress={() => run(save({ id: page }))}
              />
            </View>
          ) : null}
          {shown.origin === "savepoint" && !shown.deleted && held?.space.kind === "shared" ? (
            <Preview page={page} revId={shown.revId} />
          ) : null}
        </View>
      )}
    </Sheet>
  );
}

/** What a savepoint kept of the page's body, to read before restoring it. */
function Preview({ page, revId }: { page: Id<"pages">; revId: string }) {
  const styles = sheets[useScheme()];
  const kept = useQuery(api.rev.blocks, { id: page, revId });
  if (kept === undefined) return <Loading />;
  const numbers = numbered(kept);
  return (
    <View style={styles.preview}>
      {kept.map((block, at) => (
        <Kept block={block} key={block.block} number={numbers[at] ?? 1} />
      ))}
    </View>
  );
}

/** Each block's place in its numbered list, counted as the editor counts a run at one depth. */
function numbered(blocks: readonly { type: string; depth: number }[]): number[] {
  const counts: number[] = [];
  return blocks.map(({ type, depth }) => {
    counts.length = depth + 1;
    const next = type === "numberedListItem" ? (counts[depth] ?? 0) + 1 : 0;
    counts[depth] = next;
    return next;
  });
}

/**
 * The strip: what the chosen revision is and why, a tick for each revision from oldest to newest
 * to tap or drag along, and the one action. A press anywhere on the strip chooses the nearest
 * tick, so dragging moves through the versions.
 */
function Strip({
  revisions,
  chosen,
  editor,
  busy,
  now,
  onChoose,
  onRestore,
}: {
  revisions: readonly Revision[];
  chosen: Revision;
  editor: boolean;
  busy: boolean;
  now: number;
  onChoose: (revision: Revision) => void;
  onRestore: () => void;
}) {
  const styles = sheets[useScheme()];
  const insets = useSafeAreaInsets();
  const [width, setWidth] = useState(0);
  const refused = chosen.origin === "rejected";
  const pick = (x: number) => {
    if (width === 0 || revisions.length === 0) return;
    const at = Math.min(
      revisions.length - 1,
      Math.max(0, Math.round((x / width) * (revisions.length - 1))),
    );
    const next = revisions[at];
    if (next !== undefined && next.revId !== chosen.revId) {
      if (ios) void Haptics.selectionAsync();
      onChoose(next);
    }
  };
  const first = revisions[0];
  return (
    <View style={[styles.strip, { marginBottom: insets.bottom + space.sm }]}>
      <Text style={[text.body, styles.what]}>{what(chosen)}</Text>
      <Text style={[text.subhead, styles.muted]}>
        {refused
          ? `Not saved: ${why(chosen)} It’s kept here, as you wrote it.`
          : `${opening(ago(chosen.createdAt, now))}.`}
      </Text>
      <View
        accessibilityHint="Drag along to move through the versions"
        accessibilityLabel={`Version ${revisions.indexOf(chosen) + 1} of ${revisions.length}`}
        accessibilityRole="adjustable"
        onLayout={(event: LayoutChangeEvent) => setWidth(event.nativeEvent.layout.width)}
        onMoveShouldSetResponder={() => true}
        onResponderGrant={(event) => pick(event.nativeEvent.locationX)}
        onResponderMove={(event) => pick(event.nativeEvent.locationX)}
        onStartShouldSetResponder={() => true}
        style={styles.ticks}
      >
        {revisions.map((revision) => {
          const selected = revision.revId === chosen.revId;
          return <View key={revision.revId} style={[styles.tick, selected && styles.selected]} />;
        })}
      </View>
      <View style={styles.labels}>
        <Text style={[text.footnote, styles.muted]}>
          {first === undefined ? "" : dayOf(first.createdAt, now)}
        </Text>
        <Text style={[text.footnote, styles.muted]}>Now</Text>
      </View>
      {editor ? (
        <View style={styles.restore}>
          <Button
            busy={busy}
            label={refused ? "Save it again" : "Restore this version"}
            onPress={onRestore}
          />
        </View>
      ) : null}
    </View>
  );
}

function sheet(colors: Palette) {
  return StyleSheet.create({
    ink: { color: colors.content.primary },
    muted: { color: colors.content.secondary },
    page: { paddingHorizontal: space.xl, paddingTop: space.md },
    meta: { marginTop: space.xs },
    save: { marginTop: space.xl, alignSelf: "flex-start" },
    preview: { marginTop: space.xl },
    strip: {
      marginHorizontal: space.md,
      padding: space.lg,
      paddingTop: space.lg + 2,
      gap: 2,
      backgroundColor: colors.background.secondary,
      borderRadius: ios ? 30 : corner.sheet,
      borderCurve: "continuous",
      shadowColor: colors.shadow.e3,
      shadowOpacity: 1,
      shadowRadius: 24,
      shadowOffset: { width: 0, height: 8 },
      elevation: 4,
    },
    what: { fontWeight: "600", color: colors.content.primary },
    ticks: {
      height: 34,
      marginTop: space.lg,
      flexDirection: "row",
      alignItems: "flex-end",
      justifyContent: "space-between",
    },
    tick: {
      width: 3,
      height: 22,
      borderRadius: 2,
      backgroundColor: colors.content.secondary,
    },
    selected: {
      width: 4,
      height: 34,
      backgroundColor: colors.content.primary,
    },
    labels: { marginTop: space.sm, flexDirection: "row", justifyContent: "space-between" },
    restore: { marginTop: space.md },
  });
}

const sheets = { light: sheet(palettes.light), dark: sheet(palettes.dark) };
