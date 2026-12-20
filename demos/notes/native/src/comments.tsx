import { api } from "$convex/_generated/api";
import type { Id } from "$convex/_generated/dataModel";
import { useMutation, usePaginatedQuery, useQuery } from "convex/react";
import { useState } from "react";
import { Pressable, StyleSheet, Text, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";

import { menus, failures } from "./client";
import { type Failure } from "../../lib/failure";
import { Sheet } from "./screens";
import { Person } from "./mark";
import { palettes, space, text, useScheme, type Palette } from "./theme";
import { Banner, Button, Empty, Field, Footnote, Loading, Row } from "./ui";
import { useNow } from "./when";
import { ago } from "../../lib/when";
import { COMMENTS, readable } from "../../lib/workspace";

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
  const comments = usePaginatedQuery(api.comments.list, { page }, { initialNumItems: COMMENTS });
  const create = useMutation(api.comments.create);
  const react = useMutation(api.comments.react);
  const remove = useMutation(api.comments.remove);
  const insets = useSafeAreaInsets();
  const [draft, setDraft] = useState("");
  const [failure, setFailure] = useState<Failure | null>(null);
  const fail = (error: unknown) => setFailure(failures.decode(error));
  // A comment is plain or sealed by its space's kind, so it waits for the space: a guess would
  // write a private comment in plaintext.
  const kind = held?.space.kind;
  const send = () => {
    const body = draft.trim();
    if (body === "" || kind === undefined) return;
    setDraft("");
    create({ space, page, body }).catch(fail);
  };
  const now = useNow();
  const you = held?.member.user;
  const footer = (
    <View style={[styles.composer, { paddingBottom: insets.bottom }]}>
      <Field
        multiline
        onChangeText={setDraft}
        placeholder="Add a comment"
        style={styles.field}
        value={draft}
      />
      <Button disabled={draft.trim() === ""} label="Send" onPress={send} />
    </View>
  );
  return (
    <Sheet done footer={footer} screen={screen} title="Comments">
      {failure === null ? null : (
        <Banner action="Dismiss" failure={failure} onPress={() => setFailure(null)} />
      )}
      {comments.status === "LoadingFirstPage" ? (
        <Loading />
      ) : comments.results.length === 0 ? (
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
      {comments.status === "CanLoadMore" || comments.status === "LoadingMore" ? (
        <Row
          {...(comments.status === "CanLoadMore"
            ? { onPress: () => comments.loadMore(COMMENTS) }
            : {})}
          title={comments.status === "CanLoadMore" ? "More comments" : "Loading…"}
        />
      ) : null}
      {kind === "private" ? (
        <Footnote>Comments here are sealed: only members’ devices can read them.</Footnote>
      ) : null}
    </Sheet>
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
