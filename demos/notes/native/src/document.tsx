import { api } from "$convex/_generated/api";
import type { Id } from "$convex/_generated/dataModel";
import { useConvexConnectionState } from "convex/react";
import {
  forwardRef,
  memo,
  useCallback,
  useEffect,
  useImperativeHandle,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { AppState, Keyboard, Pressable, StyleSheet, Text, TextInput, View } from "react-native";
import {
  ScreenStackHeaderCenterView,
  type ScreenStackHeaderConfigProps,
  ScreenStackItem,
} from "react-native-screens";

import { BlockList } from "./blocks";
import type { Body } from "./body";
import { client } from "./client";
import { StatusPill } from "./pill";
import { useProtocol } from "./protocol";
import { documentStatus, type DocumentSaveState } from "./status";
import { palettes, radius, space, type, usePalette, useScheme, type Palette } from "./theme";

import { Signal } from "../../lib/signal";
import { rebase, Title } from "../../lib/title";

export type DocumentScreenHandle = {
  requestClose: () => void;
};

type DocumentScreenProps = {
  body: Body;
  documentId: Id<"documents">;
  onClose: () => void;
};

const ios = process.env.EXPO_OS === "ios";

/** The bar over a document: the platform's back button, and the status pill where a title sits. */
function documentHeader(colors: Palette, center: React.ReactNode): ScreenStackHeaderConfigProps {
  return {
    backgroundColor: colors.background.secondary,
    color: colors.content.primary,
    titleColor: colors.content.primary,
    titleFontFamily: type.family,
    children:
      center === null ? undefined : (
        <ScreenStackHeaderCenterView>{center}</ScreenStackHeaderCenterView>
      ),
  };
}

/** Where the document's read stands: its first answer, or what the query threw. */
type Read = "loading" | "found" | "missing" | { failed: unknown };

function readOf(rows: () => readonly unknown[] | undefined): Read {
  try {
    const read = rows();
    return read === undefined ? "loading" : read.length === 0 ? "missing" : "found";
  } catch (error) {
    return { failed: error };
  }
}

function DocumentPill({
  body,
  saving,
  state,
  onRetry,
}: {
  body: Body;
  saving: Signal<DocumentSaveState>;
  state: "error" | "opening" | undefined;
  onRetry: () => void;
}) {
  const connection = useConvexConnectionState();
  const protocol = useProtocol();
  const title = useSyncExternalStore(saving.subscribe, saving.get);
  const blocks = useSyncExternalStore(body.saving.subscribe, body.saving.get);
  const saved = [title, blocks].includes("error")
    ? "error"
    : [title, blocks].includes("queued")
      ? "queued"
      : "saved";
  return (
    <StatusPill onRetry={onRetry} status={documentStatus(state ?? saved, connection, protocol)} />
  );
}

function BodyFailure({ body }: { body: Body }) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const failure = useSyncExternalStore(body.failure.subscribe, body.failure.get);
  if (failure === null) return null;
  return (
    <Pressable
      accessibilityRole="button"
      android_ripple={{ color: colors.background.hover }}
      onPress={() => body.retry()}
      style={({ pressed }) => [styles.card, ios && pressed && styles.pressed]}
    >
      <Text selectable style={styles.cardTitle}>
        Change not saved
      </Text>
      <Text selectable style={styles.errorCopy}>
        {failure} Tap to dismiss and retry typing.
      </Text>
    </Pressable>
  );
}

/**
 * One document pushed over the list, under the platform's own navigation bar (iOS's back button
 * and edge swipe, Android's back arrow), its title edited in place below it.
 */
export const DocumentScreen = memo(
  forwardRef<DocumentScreenHandle, DocumentScreenProps>(function DocumentScreen(
    { body, documentId: id, onClose },
    ref,
  ) {
    const colors = usePalette();
    const styles = sheets[useScheme()];
    // Held as where it stands rather than as the answer, so an answer that only moves the title
    // re-renders nothing; the opener holds the query, so the cache answers it at once.
    const [read, setRead] = useState<Read>(() =>
      readOf(() => client.watchQuery(api.documents.read, { id }).localQueryResult()),
    );
    if (typeof read === "object") throw read.failed;
    const error = read === "missing" ? "This document is no longer available." : null;
    const [title, setTitle] = useState("");
    const [saving] = useState(() => new Signal<DocumentSaveState>("saved"));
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
      const update = (): void => {
        let row: { title: string } | undefined;
        const next = readOf(() => {
          const rows = watch.localQueryResult();
          row = rows?.[0];
          return rows;
        });
        setRead(next);
        if (row !== undefined) showTitle(row.title);
      };
      const stop = watch.onUpdate(update);
      update();
      return stop;
    }, [id, showTitle]);

    const openedDocumentId = read === "found" ? id : undefined;
    useEffect(() => {
      if (openedDocumentId === undefined) return;
      const id = openedDocumentId;
      const title = new Title(async (edit) => {
        const next = rebase(edit.view, edit.base, edit.next);
        await client.mutation(api.documents.editTitle, { id, title: next });
        return next;
      }, titleValueRef.current);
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

    const writeTitle = useCallback(
      (value: string) => {
        setTitle(value);
        titleValueRef.current = value;
        const opened = titleRef.current;
        if (!opened) return;
        saving.write("queued");
        setSaveError(null);
        void opened.title.type(value).then(
          () => {
            if (opened.title.pending) return;
            saving.write("saved");
          },
          (reason: unknown) => {
            saving.write("error");
            setSaveError(errorMessage(reason));
          },
        );
      },
      [saving],
    );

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

    const editable = read === "found";
    const pillState = error !== null ? "error" : editable ? undefined : "opening";
    const retry = useCallback(() => {
      if (error !== null) return requestClose();
      body.retry();
      flushTitle();
    }, [body, error, flushTitle, requestClose]);
    const headerConfig = useMemo(
      () =>
        documentHeader(
          colors,
          <DocumentPill body={body} onRetry={retry} saving={saving} state={pillState} />,
        ),
      [body, colors, pillState, retry, saving],
    );

    return (
      <ScreenStackItem
        contentStyle={styles.page}
        headerConfig={headerConfig}
        onDismissed={onClose}
        onHeaderBackButtonClicked={requestClose}
        screenId={`document:${id}`}
      >
        {error !== null ? (
          <Unavailable message={error} onClose={requestClose} />
        ) : (
          <BlockList
            body={body}
            header={
              <View style={styles.header}>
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
                  selectionColor={colors.accent.base}
                  submitBehavior="blurAndSubmit"
                  style={[styles.titleInput, !editable && styles.titleDisabled]}
                  underlineColorAndroid="transparent"
                  value={title}
                />
                {saveError !== null ? (
                  <Pressable
                    accessibilityRole="button"
                    android_ripple={{ color: colors.background.hover }}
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
                <BodyFailure body={body} />
              </View>
            }
          />
        )}
      </ScreenStackItem>
    );
  }),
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
  const styles = sheets[useScheme()];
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
  const colors = usePalette();
  const styles = sheets[useScheme()];
  return (
    <Pressable
      accessibilityRole="button"
      android_ripple={{ color: colors.background.hover }}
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
  const colors = usePalette();
  const styles = sheets[useScheme()];
  return (
    <ScreenStackItem
      contentStyle={styles.page}
      headerConfig={documentHeader(colors, null)}
      onDismissed={onClose}
      onHeaderBackButtonClicked={onClose}
      screenId={`document:${documentId}`}
    >
      <Unavailable message={errorMessage(error)} onClose={onClose} onRetry={onRetry} />
    </ScreenStackItem>
  );
}

function sheet(colors: Palette) {
  return StyleSheet.create({
    page: {
      flex: 1,
      backgroundColor: colors.background.secondary,
    },
    header: {
      gap: space.md,
      paddingLeft: 22,
      paddingBottom: space.sm,
    },
    titleInput: {
      fontFamily: type.family,
      color: colors.content.primary,
      fontSize: type.size.heading1,
      fontWeight: "700",
      lineHeight: 34,
      paddingHorizontal: 0,
      paddingVertical: space.xs,
      textAlignVertical: "top",
    },
    titleDisabled: {
      opacity: 0.82,
    },
    state: {
      padding: space.xxl,
    },
    card: {
      width: "100%",
      maxWidth: 440,
      gap: 10,
      overflow: "hidden",
      borderWidth: 1,
      borderColor: colors.line.standard,
      borderRadius: 12,
      borderCurve: "continuous",
      backgroundColor: colors.background.primary,
      padding: space.xl,
    },
    cardTitle: {
      fontFamily: type.family,
      color: colors.content.primary,
      fontSize: 20,
      fontWeight: "600",
    },
    errorCopy: {
      fontFamily: type.family,
      color: colors.content.error,
      fontSize: type.size.footnote,
      lineHeight: 19,
    },
    actions: {
      flexDirection: "row",
      flexWrap: "wrap",
      gap: space.sm,
      marginTop: 6,
    },
    button: {
      overflow: "hidden",
      borderRadius: ios ? radius.small : radius.pill,
      borderCurve: "continuous",
      backgroundColor: colors.accent.base,
      paddingHorizontal: ios ? 14 : space.xxl,
      paddingVertical: ios ? 9 : 10,
    },
    pressed: {
      opacity: 0.7,
    },
    buttonLabel: {
      fontFamily: type.family,
      color: colors.content.primary,
      fontSize: ios ? type.size.footnote : 14,
      fontWeight: ios ? "600" : "500",
    },
  });
}

const sheets = { light: sheet(palettes.light), dark: sheet(palettes.dark) };
