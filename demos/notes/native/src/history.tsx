import { api } from "$convex/_generated/api";
import type { Id } from "$convex/_generated/dataModel";
import * as Haptics from "expo-haptics";
import { useMutation, usePaginatedQuery, useQuery, type PaginationStatus } from "convex/react";
import { useState } from "react";
import { StyleSheet, Text, View, type LayoutChangeEvent } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";

import { named } from "./commands";
import { navigator, failures } from "./client";
import {
  called,
  keptText,
  keptTitle,
  strip,
  unexplained,
  unsavedTitle,
  why,
  type Revision,
  type Unsaved,
} from "../../lib/refused";
import { what } from "./refusal";
import { Sheet } from "./screens";
import { corner, ios, palettes, space, text, useScheme, type Palette } from "./theme";
import { Kept } from "./blocks";
import { Banner, Button, Details, Empty, Loading } from "./ui";
import { opening, useNow } from "./when";
import { ago, dayOf } from "../../lib/when";

import { numbers } from "../../lib/kinds";
import { body, PAGE } from "../../lib/workspace";
import { Submission } from "../../lib/submission";
import { useSignal } from "../../lib/hooks";

/** How many revisions a page of the history reads. */

/**
 * A page's history (§8.2 History): the page as each revision kept it, and a strip of its
 * revisions, oldest to newest, to drag along: its saved versions and every write of it the
 * deployment refused, which stays here, never lost (principles.NoLoss). iOS: a full sheet with
 * Done. Android: the same strip in a full-screen dialog.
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
  const revisions = usePaginatedQuery(api.rev.list, { id: page }, { initialNumItems: PAGE });
  const refused = usePaginatedQuery(api.rev.refused, { id: page }, { initialNumItems: PAGE });
  const loading = revisions.status === "LoadingFirstPage" || refused.status === "LoadingFirstPage";
  const save = useMutation(api.rev.create);
  const restore = useMutation(api.rev.restore);
  const [chosen, setChosen] = useState<string | null>(null);
  const [submission] = useState(() => new Submission((error) => failures.decode(error)));
  const step = useSignal(submission.state);
  const editor = held !== undefined && held.member.role !== "viewer";
  const oldest = strip(revisions.results);
  const shown = oldest.find((revision) => revision.revId === chosen) ?? oldest.at(-1);
  const run = async (work: Promise<unknown>, after?: () => void) => {
    if (await submission.run(work)) after?.();
  };
  const current = read === undefined || read === null ? "" : named(read.page);
  const now = useNow();
  const footer =
    loading || shown === undefined ? null : (
      <Strip
        busy={step.kind === "asked"}
        chosen={shown}
        editor={editor}
        now={now}
        onChoose={(revision) => setChosen(revision.revId)}
        more={revisions.status}
        onEarlier={() => revisions.loadMore(PAGE)}
        onRestore={() =>
          void run(restore({ id: page, revId: shown.revId }), () => navigator.dismissed(screen))
        }
        revisions={oldest}
      />
    );
  return (
    <Sheet detents={[1]} done footer={footer} full screen={screen} title="History">
      {step.kind === "failed" ? <Banner failure={step.failure} /> : null}
      {loading ? (
        <Loading />
      ) : shown === undefined && revisions.status !== "Exhausted" ? (
        // A first page holding only the active revision: earlier ones may still be behind it.
        <View style={styles.page}>
          <Button
            busy={revisions.status === "LoadingMore"}
            kind={ios ? "secondary" : "tonal"}
            label="Show earlier versions"
            onPress={() => revisions.loadMore(PAGE)}
          />
        </View>
      ) : shown === undefined ? (
        <Empty
          body="A saved version keeps the page as it is now. An edit the server doesn’t accept is kept here too."
          title={refused.results.length === 0 ? "No history yet" : "No versions yet"}
        >
          {editor ? (
            <Button
              busy={step.kind === "asked"}
              label="Save a version"
              onPress={() => void run(save({ id: page }))}
            />
          ) : null}
        </Empty>
      ) : (
        <View style={styles.page}>
          <Text style={[text.page, styles.ink]}>
            {shown.deleted ? current : (keptTitle(shown) ?? current)}
          </Text>
          <Text style={[text.footnote, styles.muted, styles.meta]}>
            {opening(ago(shown.createdAt, now))}
          </Text>
          {editor ? (
            <View style={styles.save}>
              <Button
                busy={step.kind === "asked"}
                kind={ios ? "secondary" : "tonal"}
                label="Save a version now"
                onPress={() => void run(save({ id: page }))}
              />
            </View>
          ) : null}
          {shown.origin === "savepoint" && !shown.deleted && held?.space.kind === "shared" ? (
            <Preview page={page} revId={shown.revId} />
          ) : null}
        </View>
      )}
      {loading || refused.results.length === 0 ? null : (
        <View accessibilityLabel="Edits that weren’t saved" style={[styles.page, styles.preview]}>
          {refused.results.map((refusal) => (
            <Refused key={refusal.revId} now={now} refusal={refusal} />
          ))}
          {refused.status === "Exhausted" ? null : (
            <Button
              busy={refused.status === "LoadingMore"}
              kind={ios ? "secondary" : "tonal"}
              label="Show earlier edits"
              onPress={() => refused.loadMore(PAGE)}
            />
          )}
        </View>
      )}
    </Sheet>
  );
}

/**
 * One edit of the page or its blocks the deployment refused, dismissed or not (`rev:refused`): when,
 * why, and the text it kept, selectable to copy.
 */
function Refused({ refusal, now }: { refusal: Unsaved; now: number }) {
  const styles = sheets[useScheme()];
  const kept = keptText(refusal);
  const code = unexplained(called(refusal));
  return (
    <View style={styles.refusal}>
      <Text style={[text.body, styles.ink]}>{unsavedTitle(refusal)}</Text>
      <Text style={[text.footnote, styles.muted]}>
        {`${opening(ago(refusal.createdAt, now))}. ${why(called(refusal))}`}
      </Text>
      {kept === undefined ? null : (
        <Text selectable style={[text.body, styles.ink]}>
          {kept}
        </Text>
      )}
      {code === undefined ? null : <Details code={code} />}
    </View>
  );
}

/** What a savepoint kept of the page's body, to read before restoring it. */
function Preview({ page, revId }: { page: Id<"pages">; revId: string }) {
  const styles = sheets[useScheme()];
  const kept = useQuery(api.rev.blocks, { id: page, revId });
  if (kept === undefined) return <Loading />;
  const opened = kept.map((block) => ({ ...block, ...body(block) }));
  const shown = numbers(opened);
  return (
    <View style={styles.preview}>
      {opened.map((block, at) => (
        <Kept block={block} key={block.block} number={shown[at] ?? 1} />
      ))}
    </View>
  );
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
  more,
  onEarlier,
  onRestore,
}: {
  revisions: readonly Revision[];
  chosen: Revision;
  editor: boolean;
  busy: boolean;
  now: number;
  onChoose: (revision: Revision) => void;
  /** Where `rev:list` stands: Earlier shows until it is exhausted, loading while a page loads. */
  more: PaginationStatus;
  /** Loads the page of revisions before the oldest shown. */
  onEarlier: () => void;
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
          : chosen.origin === "replaced"
            ? "Saved, but not as you typed it, since the page had changed."
            : `${opening(ago(chosen.createdAt, now))}.`}
      </Text>
      {refused && unexplained(chosen) !== undefined ? <Details code={unexplained(chosen)} /> : null}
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
        {more === "Exhausted" ? (
          <Text style={[text.footnote, styles.muted]}>
            {first === undefined ? "" : dayOf(first.createdAt, now)}
          </Text>
        ) : (
          <Text
            accessibilityRole="button"
            accessibilityState={{ busy: more === "LoadingMore", disabled: more !== "CanLoadMore" }}
            onPress={more === "CanLoadMore" ? onEarlier : undefined}
            style={[text.footnote, more === "CanLoadMore" ? styles.ink : styles.muted]}
          >
            Earlier
          </Text>
        )}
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
    refusal: { marginBottom: space.lg, gap: 2 },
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
