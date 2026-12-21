import { api } from "$convex/_generated/api";
import type { Id } from "$convex/_generated/dataModel";
import { draft as drafted, save } from "$local/comments";
import { useMutation, usePaginatedQuery, useQuery } from "convex/react";
import { useState } from "react";
import { Pressable, StyleSheet, Text, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";

import { menus, failures } from "./client";
import { type Failure } from "../../lib/failure";
import { Sheet } from "./screens";
import { Person } from "./mark";
import { palettes, space, text, useScheme, type Palette } from "./theme";
import { Banner, Button, Empty, Field, Footnote, Loading, Further } from "./ui";
import { useNow } from "./when";
import { ago } from "../../lib/when";
import { PAGE, readable } from "../../lib/workspace";

/**
 * A page's comments, oldest first, each with its reactions, which add up across devices rather
 * than overwrite; a private space's are sealed to its members like its pages.
 */
export function CommentsSheet({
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
  const comments = usePaginatedQuery(api.comments.list, { page }, { initialNumItems: PAGE });
  const react = useMutation(api.comments.react);
  const remove = useMutation(api.comments.remove);
  const kept = useQuery(drafted, { page });
  const [failure, setFailure] = useState<Failure | null>(null);
  const fail = (error: unknown) => setFailure(failures.decode(error));
  // A comment is plain or sealed by its space's kind, so it waits for the space: a guess would
  // write a private comment in plaintext.
  const kind = held?.space.kind;
  const now = useNow();
  const you = held?.member.user;
  const footer =
    kept === undefined ? null : (
      <Composer
        key={page}
        kept={kept}
        onFailure={fail}
        page={page}
        sealing={kind !== undefined}
        space={space}
      />
    );
  return (
    <Sheet done footer={footer} screen={screen} title="Comments">
      {failure === null ? null : (
        <Banner action="Dismiss" failure={failure} onPress={() => setFailure(null)} />
      )}
      {comments.status === "LoadingFirstPage" ? (
        <Loading />
      ) : comments.results.length === 0 && comments.status === "Exhausted" ? (
        <Empty
          body="Say something about this page to the people it’s shared with."
          title="No comments yet"
        />
      ) : (
        comments.results.map((comment) => (
          <Pressable
            delayLongPress={350}
            disabled={comment.author !== you && held?.member.role !== "owner"}
            key={comment._id}
            onLongPress={() =>
              menus.show(undefined, [
                {
                  label: "Delete comment",
                  destructive: true,
                  run: () => void remove({ id: comment._id }).catch(fail),
                },
              ])
            }
            style={styles.comment}
          >
            <Person name={comment.name} size={32} />
            <View style={styles.copy}>
              <View style={styles.meta}>
                <Text style={[text.subhead, styles.author]}>
                  {comment.author === you ? "You" : comment.name}
                </Text>
                <Text style={[text.footnote, styles.muted]}>{ago(comment._creationTime, now)}</Text>
              </View>
              <Text selectable style={[text.prose, styles.body]}>
                {readable(comment.body)}
              </Text>
              <Pressable
                accessibilityLabel={
                  comment.reactions === 0 ? "React" : `React, ${comment.reactions} so far`
                }
                accessibilityRole="button"
                hitSlop={8}
                onPress={() => void react({ id: comment._id, delta: 1 }).catch(fail)}
                style={styles.reaction}
              >
                <Text style={[text.footnote, styles.muted]}>
                  {comment.reactions === 0 ? "👍" : `👍 ${comment.reactions}`}
                </Text>
              </Pressable>
            </View>
          </Pressable>
        ))
      )}
      <Further onMore={() => comments.loadMore(PAGE)} status={comments.status} />
      {kind === "private" ? (
        <Footnote>Comments here are sealed: only members’ devices can read them.</Footnote>
      ) : null}
    </Sheet>
  );
}

/**
 * The box a comment is typed in, opened with this device's unsent draft of the page and keeping
 * each change as it (`local/comments`), so a relaunch shows what was typed, offline too.
 */
function Composer({
  space,
  page,
  kept,
  sealing,
  onFailure,
}: {
  space: Id<"spaces">;
  page: Id<"pages">;
  kept: string;
  /** Whether the space's kind has loaded, which decides whether the comment is sealed. */
  sealing: boolean;
  onFailure: (error: unknown) => void;
}) {
  const styles = sheets[useScheme()];
  const insets = useSafeAreaInsets();
  const create = useMutation(api.comments.create);
  const keep = useMutation(save);
  const [draft, setDraft] = useState(kept);
  const edit = (body: string) => {
    setDraft(body);
    keep({ page, body }).catch(onFailure);
  };
  const send = () => {
    const body = draft.trim();
    if (body === "" || !sealing) return;
    edit("");
    create({ space, page, body }).catch((error: unknown) => {
      edit(body);
      onFailure(error);
    });
  };
  return (
    <View style={[styles.composer, { paddingBottom: insets.bottom }]}>
      <Field
        multiline
        onChangeText={edit}
        placeholder="Add a comment"
        style={styles.field}
        value={draft}
      />
      <Button disabled={draft.trim() === ""} label="Send" onPress={send} />
    </View>
  );
}

function sheet(colors: Palette) {
  return StyleSheet.create({
    comment: {
      flexDirection: "row",
      gap: space.md,
      paddingHorizontal: space.xl,
      paddingVertical: space.sm,
    },
    copy: { flex: 1, gap: space.xs },
    meta: { flexDirection: "row", alignItems: "baseline", gap: space.sm },
    author: { fontWeight: "600", color: colors.content.primary },
    muted: { color: colors.content.secondary },
    body: { color: colors.content.primary },
    reaction: {
      alignSelf: "flex-start",
      paddingHorizontal: space.sm,
      paddingVertical: 2,
      borderRadius: 999,
      backgroundColor: colors.background.primary,
    },
    composer: {
      flexDirection: "row",
      alignItems: "flex-end",
      gap: space.sm,
      paddingHorizontal: space.lg,
      paddingTop: space.sm,
      marginBottom: space.sm,
    },
    field: { flex: 1, minHeight: 44 },
  });
}

const sheets = { light: sheet(palettes.light), dark: sheet(palettes.dark) };
