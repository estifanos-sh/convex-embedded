import { api } from "$convex/_generated/api";
import type { Id } from "$convex/_generated/dataModel";
import { useConvexConnectionState, useQuery } from "convex/react";
import { forwardRef, useCallback, useEffect, useImperativeHandle, useRef, useState } from "react";
import {
  AppState,
  Keyboard,
  Pressable,
  ScrollView,
  StyleSheet,
  Text,
  TextInput,
  View,
} from "react-native";
import {
  ScreenStackHeaderCenterView,
  type ScreenStackHeaderConfigProps,
  ScreenStackItem,
} from "react-native-screens";

import { client } from "./client";
import { StatusPill } from "./pill";
import { documentStatus, type DocumentSaveState } from "./status";
import { colors, fontSize, radius, spacing } from "./theme";

import { Title } from "../../lib/title";

export type DocumentScreenHandle = {
  requestClose: () => void;
};

type DocumentScreenProps = {
  documentId: Id<"documents">;
  onClose: () => void;
};

const ios = process.env.EXPO_OS === "ios";

/** The bar over a document: the platform's back button, and the status pill where a title sits. */
function documentHeader(center: React.ReactNode): ScreenStackHeaderConfigProps {
  return {
    backgroundColor: colors.background.secondary,
    color: colors.content.primary,
    titleColor: colors.content.primary,
    children:
      center === null ? undefined : (
        <ScreenStackHeaderCenterView>{center}</ScreenStackHeaderCenterView>
      ),
  };
}

/**
 * One document pushed over the list, under the platform's own navigation bar (iOS's back button
 * and edge swipe, Android's back arrow), its title edited in place below it.
 */
export const DocumentScreen = forwardRef<DocumentScreenHandle, DocumentScreenProps>(
  function DocumentScreen({ documentId: id, onClose }, ref) {
    const connection = useConvexConnectionState();
    const rows = useQuery(api.documents.read, { id });
    const row = rows?.[0];
    const error =
      rows !== undefined && row === undefined ? "This document is no longer available." : null;
    const [title, setTitle] = useState("");
    const [saveState, setSaveState] = useState<DocumentSaveState>("saved");
    const [saveError, setSaveError] = useState<string | null>(null);
    const titleRef = useRef<{ title: Title } | null>(null);
    const titleValueRef = useRef("");
    const flushRef = useRef<() => void>(() => {});

    // An edge swipe or the bar's back button pops the screen natively before any handler of ours
    // runs, so a failed save is written again as the screen leaves. Declared before the title
    // binding's effect: cleanups run in order, and this one needs the binding still open.
    useEffect(() => () => flushRef.current(), []);

    // A read reaches the open binding as it arrives, which keeps the draft while a typed title is
    // still unauthored; with no binding open yet, the read is the title.
    const showTitle = useCallback((read: string) => {
      const opened = titleRef.current;
      if (opened) {
        opened.title.read(read);
        return;
      }
      titleValueRef.current = read;
      setTitle(read);
    }, []);

    // The title is read from the watch as it delivers, never from a render's effect: a read taken
    // later than it arrived would undo the keystrokes a save still pending authored.
    useEffect(() => {
      const watch = client.watchQuery(api.documents.read, { id });
      const read = (): void => {
        let row: { title: string } | undefined;
        try {
          row = watch.localQueryResult()?.[0];
        } catch {
          return;
        }
        if (row !== undefined) showTitle(row.title);
      };
      const stop = watch.onUpdate(read);
      read();
      return stop;
    }, [id, showTitle]);

    const openedDocumentId = row?._id;
    useEffect(() => {
      if (openedDocumentId === undefined) return;
      const id = openedDocumentId;
      const title = new Title(
        (edit) => client.mutation(api.documents.editTitle, { id, ...edit }),
        titleValueRef.current,
      );
      titleRef.current = { title };
      const stop = title.subscribe(() => {
        titleValueRef.current = title.draft;
        setTitle(title.draft);
      });
      return () => {
        stop();
        titleRef.current = null;
      };
    }, [openedDocumentId]);

    const writeTitle = useCallback((value: string) => {
      setTitle(value);
      titleValueRef.current = value;
      const opened = titleRef.current;
      if (!opened) return;
      setSaveState("queued");
      setSaveError(null);
      void opened.title.type(value).then(
        () => {
          if (opened.title.pending) return;
          setSaveState("saved");
        },
        (reason: unknown) => {
          setSaveState("error");
          setSaveError(errorMessage(reason));
        },
      );
    }, []);

    const flushTitle = useCallback(() => {
      const opened = titleRef.current;
      if (!opened) return;
      if (saveError !== null) {
        writeTitle(titleValueRef.current);
        return;
      }
      void opened.title.settled;
    }, [saveError, writeTitle]);

    useEffect(() => {
      const subscription = AppState.addEventListener("change", (state) => {
        if (state !== "active") flushTitle();
      });
      return () => subscription.remove();
    }, [flushTitle]);

    useEffect(() => {
      flushRef.current = flushTitle;
    }, [flushTitle]);

    const requestClose = useCallback(() => {
      Keyboard.dismiss();
      flushTitle();
      onClose();
    }, [flushTitle, onClose]);
    useImperativeHandle(ref, () => ({ requestClose }), [requestClose]);

    const editable = row !== undefined && error === null;
    const status = documentStatus(
      error !== null ? "error" : editable ? saveState : "opening",
      connection,
    );

    return (
      <ScreenStackItem
        contentStyle={styles.page}
        headerConfig={documentHeader(
          <StatusPill onRetry={error !== null ? requestClose : flushTitle} status={status} />,
        )}
        onDismissed={onClose}
        onHeaderBackButtonClicked={requestClose}
        screenId={`document:${id}`}
      >
        {error !== null ? (
          <Unavailable message={error} onClose={requestClose} />
        ) : (
          <ScrollView
            contentContainerStyle={styles.content}
            contentInsetAdjustmentBehavior="automatic"
            keyboardDismissMode={ios ? "interactive" : "on-drag"}
            keyboardShouldPersistTaps="handled"
            style={styles.page}
          >
            <TextInput
              accessibilityLabel="Document title"
              autoCapitalize="sentences"
              cursorColor={colors.content.primary}
              editable={editable}
              maxLength={90}
              multiline
              onChangeText={writeTitle}
              onEndEditing={flushTitle}
              onSubmitEditing={flushTitle}
              placeholder="Untitled"
              placeholderTextColor={colors.content.tertiary}
              returnKeyType="done"
              selectionColor={ios ? colors.content.primary : colors.accent}
              submitBehavior="blurAndSubmit"
              style={[styles.titleInput, !editable && styles.titleDisabled]}
              underlineColorAndroid="transparent"
              value={title}
            />
            {saveError !== null ? (
              <Pressable
                accessibilityRole="button"
                android_ripple={{ color: colors.ripple }}
                onPress={flushTitle}
                style={({ pressed }) => [styles.card, ios && pressed && styles.pressed]}
              >
                <Text selectable style={styles.cardTitle}>
                  Title not saved
                </Text>
                <Text selectable style={styles.errorCopy}>
                  {saveError} Tap to retry.
                </Text>
              </Pressable>
            ) : null}
          </ScrollView>
        )}
      </ScreenStackItem>
    );
  },
);

function Unavailable({
  message,
  onClose,
  onRetry,
}: {
  message: string;
  onClose: () => void;
  onRetry?: () => void;
}) {
  return (
    <View style={[styles.page, styles.state]}>
      <View style={styles.card}>
        <Text selectable style={styles.cardTitle}>
          Document unavailable
        </Text>
        <Text selectable style={styles.errorCopy}>
          {message}
        </Text>
        <View style={styles.actions}>
          {onRetry ? <CardButton label="Open again" onPress={onRetry} /> : null}
          <CardButton label="Back to documents" onPress={onClose} />
        </View>
      </View>
    </View>
  );
}

function CardButton({ label, onPress }: { label: string; onPress: () => void }) {
  return (
    <Pressable
      accessibilityRole="button"
      android_ripple={{ color: colors.ripple }}
      onPress={onPress}
      style={({ pressed }) => [styles.button, ios && pressed && styles.pressed]}
    >
      <Text style={styles.buttonLabel}>{label}</Text>
    </Pressable>
  );
}

function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/** The document's query threw: what it said, and a retry that reads it again. */
export function DocumentFailure({
  documentId,
  error,
  onClose,
  onRetry,
}: {
  documentId: Id<"documents">;
  error: unknown;
  onClose: () => void;
  onRetry: () => void;
}) {
  return (
    <ScreenStackItem
      contentStyle={styles.page}
      headerConfig={documentHeader(null)}
      onDismissed={onClose}
      onHeaderBackButtonClicked={onClose}
      screenId={`document:${documentId}`}
    >
      <Unavailable message={errorMessage(error)} onClose={onClose} onRetry={onRetry} />
    </ScreenStackItem>
  );
}

const styles = StyleSheet.create({
  page: {
    flex: 1,
    backgroundColor: colors.background.secondary,
  },
  content: {
    gap: spacing.lg,
    paddingHorizontal: spacing.xl,
    paddingTop: spacing.sm,
    paddingBottom: spacing.xxxl,
  },
  titleInput: {
    color: colors.content.primary,
    fontSize: fontSize.display,
    fontWeight: "700",
    lineHeight: 34,
    paddingHorizontal: 0,
    paddingVertical: spacing.xs,
    textAlignVertical: "top",
  },
  titleDisabled: {
    opacity: 0.82,
  },
  state: {
    padding: spacing.xxl,
  },
  card: {
    width: "100%",
    maxWidth: 440,
    gap: 10,
    overflow: "hidden",
    borderWidth: 1,
    borderColor: colors.border,
    borderRadius: 12,
    borderCurve: "continuous",
    backgroundColor: colors.background.primary,
    padding: spacing.xl,
  },
  cardTitle: {
    color: colors.content.primary,
    fontSize: 20,
    fontWeight: "600",
  },
  errorCopy: {
    color: colors.content.error,
    fontSize: fontSize.footnote,
    lineHeight: 19,
  },
  actions: {
    flexDirection: "row",
    flexWrap: "wrap",
    gap: spacing.sm,
    marginTop: 6,
  },
  button: {
    overflow: "hidden",
    borderRadius: ios ? radius.md : radius.full,
    borderCurve: "continuous",
    backgroundColor: colors.accent,
    paddingHorizontal: ios ? 14 : spacing.xxl,
    paddingVertical: ios ? 9 : 10,
  },
  pressed: {
    opacity: 0.7,
  },
  buttonLabel: {
    color: colors.content.primary,
    fontSize: ios ? fontSize.footnote : 14,
    fontWeight: ios ? "600" : "500",
  },
});
