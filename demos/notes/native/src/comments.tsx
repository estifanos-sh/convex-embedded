import { api } from "$convex/_generated/api";
import type { Id } from "$convex/_generated/dataModel";
import { useMutation, usePaginatedQuery, useQuery } from "convex/react";
import { useState, useSyncExternalStore } from "react";
import { Pressable, StyleSheet, Text, View } from "react-native";

import { account, menus } from "./client";
import { said } from "./failure";
import { Icon } from "./icon";
import { Sheet } from "./screens";
import { Avatar } from "./sidebar";
import { icon, palettes, radius, space, type, usePalette, useScheme, type Palette } from "./theme";
import { Banner, Button, Empty, Field, Loading } from "./ui";
import { ago } from "./when";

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
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const held = useQuery(api.spaces.get, { id: space });
  const comments = usePaginatedQuery(api.comments.list, { page }, { initialNumItems: 64 });
  const create = useMutation(api.comments.create);
  const react = useMutation(api.comments.react);
  const remove = useMutation(api.comments.remove);
  const me = useSyncExternalStore(account.state.subscribe, account.state.get).name ?? "";
  const [draft, setDraft] = useState("");
  const [failure, setFailure] = useState<string | null>(null);
  const fail = (error: unknown) => setFailure(said(error));
  const sealed = held?.space.kind === "private";
  const send = () => {
    const body = draft.trim();
    if (body === "") return;
    setDraft("");
    create(sealed ? { space, page, body: "", sealed: body } : { space, page, body }).catch(fail);
  };
  const now = Date.now();
  return (
    <Sheet screen={screen} title="Comments">
      {failure === null ? null : (
        <View style={styles.pad}>
          <Banner action="Dismiss" message={failure} onPress={() => setFailure(null)} />
        </View>
      )}
      {comments.status === "LoadingFirstPage" ? (
        <Loading />
      ) : comments.results.length === 0 ? (
        <Empty
          body="Start the discussion about this page."
          glyph="comment"
          title="No comments yet"
        />
      ) : (
        comments.results.map((comment) => (
          <Pressable
            delayLongPress={350}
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
            <Avatar name={comment.name} size={28} />
            <View style={styles.copy}>
              <Text style={styles.meta}>
                <Text style={styles.author}>{comment.name}</Text>
                {comment.name.toLowerCase() === me.toLowerCase() ? " · you" : ""} ·{" "}
                {ago(comment._creationTime, now)}
              </Text>
              <Text selectable style={styles.body}>
                {comment.sealed ?? comment.body}
              </Text>
              <Pressable
                accessibilityLabel={`React, ${comment.reactions} so far`}
                accessibilityRole="button"
                hitSlop={8}
                onPress={() => void react({ id: comment._id, delta: 1 }).catch(fail)}
                style={styles.reaction}
              >
                <Text style={styles.reactionText}>👍 {comment.reactions}</Text>
              </Pressable>
            </View>
          </Pressable>
        ))
      )}
      <View style={styles.composer}>
        <Field
          multiline
          onChangeText={setDraft}
          placeholder="Add a comment"
          style={styles.field}
          value={draft}
        />
        <Button disabled={draft.trim() === ""} label="Send" onPress={send} />
      </View>
      <View style={styles.footnote}>
        {sealed ? (
          <>
            <Icon color={colors.status.sealed} name="locked" size={icon.sm - 2} />
            <Text style={styles.note}>Comments in a private space are end-to-end encrypted.</Text>
          </>
        ) : null}
      </View>
    </Sheet>
  );
}

function sheet(colors: Palette) {
  return StyleSheet.create({
    pad: { paddingHorizontal: space.lg },
    comment: {
      flexDirection: "row",
      gap: space.md,
      paddingHorizontal: space.xl,
      paddingVertical: space.sm,
    },
    copy: { flex: 1, gap: space.xs },
    meta: { fontFamily: type.family, fontSize: type.size.caption, color: colors.content.tertiary },
    author: { fontWeight: "600", color: colors.content.primary },
    body: {
      fontFamily: type.family,
      fontSize: type.size.body,
      lineHeight: type.size.body * type.leading.body,
      color: colors.content.primary,
    },
    reaction: {
      alignSelf: "flex-start",
      paddingHorizontal: space.sm,
      paddingVertical: 2,
      borderRadius: radius.pill,
      backgroundColor: colors.background.inset,
    },
    reactionText: {
      fontFamily: type.family,
      fontSize: type.size.caption,
      color: colors.content.secondary,
    },
    composer: {
      flexDirection: "row",
      alignItems: "flex-end",
      gap: space.sm,
      paddingHorizontal: space.xl,
      paddingTop: space.lg,
    },
    field: { flex: 1, minHeight: 44, paddingTop: 12 },
    footnote: {
      flexDirection: "row",
      alignItems: "center",
      gap: space.xs,
      paddingHorizontal: space.xl,
    },
    note: { fontFamily: type.family, fontSize: type.size.footnote, color: colors.content.tertiary },
  });
}

const sheets = { light: sheet(palettes.light), dark: sheet(palettes.dark) };
