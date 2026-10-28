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

/**
 * The title's save state, which only the bar's pill reads, so a save settling re-renders the
 * pill and not the screen.
 */
class Saving {
  #state: DocumentSaveState = "saved";
  readonly #listeners = new Set<() => void>();

  readonly read = (): DocumentSaveState => this.#state;

  readonly subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => {
      this.#listeners.delete(listener);
    };
  };

  set(state: DocumentSaveState): void {
    if (state === this.#state) return;
    this.#state = state;
    for (const listener of this.#listeners) listener();
  }
}

/** The pill over a document, which alone reads the connection and the save state. */
function DocumentPill({
  saving,
  state,
  onRetry,
}: {
  saving: Saving;
  state: "error" | "opening" | undefined;
  onRetry: () => void;
}) {
  const connection = useConvexConnectionState();
  const saved = useSyncExternalStore(saving.subscribe, saving.read);
  return <StatusPill onRetry={onRetry} status={documentStatus(state ?? saved, connection)} />;
}

/**
 * One document pushed over the list, under the platform's own navigation bar (iOS's back button
 * and edge swipe, Android's back arrow), its title edited in place below it.
 */
export const DocumentScreen = memo(
  forwardRef<DocumentScreenHandle, DocumentScreenProps>(function DocumentScreen(
    { documentId: id, onClose },
    ref,
  ) {
    // Held as where it stands rather than as the answer, so an answer that only moves the title
    // re-renders nothing; the opener holds the query, so the cache answers it at once.
    const [read, setRead] = useState<Read>(() =>
      readOf(() => client.watchQuery(api.documents.read, { id }).localQueryResult()),
    );
    if (typeof read === "object") throw read.failed;
    const error = read === "missing" ? "This document is no longer available." : null;
    const [title, setTitle] = useState("");
    const [saving] = useState(() => new Saving());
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

    const writeTitle = useCallback(
      (value: string) => {
        setTitle(value);
        titleValueRef.current = value;
        const opened = titleRef.current;
        if (!opened) return;
        saving.set("queued");
        setSaveError(null);
        void opened.title.type(value).then(
          () => {
            if (opened.title.pending) return;
            saving.set("saved");
          },
          (reason: unknown) => {
            saving.set("error");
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
    const retry = error !== null ? requestClose : flushTitle;
    const headerConfig = useMemo(
      () => documentHeader(<DocumentPill onRetry={retry} saving={saving} state={pillState} />),
      [pillState, retry, saving],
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
