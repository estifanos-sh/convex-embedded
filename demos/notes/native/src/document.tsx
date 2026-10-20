import { api } from "$convex/_generated/api";
import type { Id } from "$convex/_generated/dataModel";
import type { ConnectionState } from "convex/browser";
import { useConvexConnectionState, useQuery } from "convex/react";
import { forwardRef, useCallback, useEffect, useImperativeHandle, useRef, useState } from "react";
import { AppState, Keyboard, Pressable, StyleSheet, Text, TextInput, View } from "react-native";

import { client } from "./client";
import { markMaterialized } from "./perf";
import { documentStatus, type DocumentSaveState, type DocumentStatusTone } from "./status";
import { colors } from "./theme";

import { Title } from "../../lib/title";

export type DocumentScreenHandle = {
  requestClose: () => void;
};

type DocumentScreenProps = {
  active?: boolean;
  documentId?: string;
  onClose: () => void;
  onReady?: (id: string) => void;
};

export const DocumentScreen = forwardRef<DocumentScreenHandle, DocumentScreenProps>(
  function DocumentScreen({ active = true, documentId: id, onClose, onReady }, ref) {
    const connection = useConvexConnectionState();
    const rows = useQuery(api.documents.read, id ? { id: id as Id<"documents"> } : "skip");
    const row = rows?.[0];
    const loading = id !== undefined && rows === undefined;
    const error = !id
      ? "This document link is missing an id."
      : rows !== undefined && row === undefined
        ? "This document is no longer available."
        : null;
    const [title, setTitle] = useState("");
    const [saveState, setSaveState] = useState<DocumentSaveState>("saved");
    const [saveError, setSaveError] = useState<string | null>(null);
    const titleRef = useRef<{ title: Title } | null>(null);
    const titleValueRef = useRef("");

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
      if (!id) return;
      const watch = client.watchQuery(api.documents.read, { id: id as Id<"documents"> });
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

    useEffect(() => {
      setSaveState("saved");
      setSaveError(null);
    }, [id]);

    const loaded = rows !== undefined;
    useEffect(() => {
      if (!active || !id || !loaded) return;
      markMaterialized(id);
      onReady?.(id);
    }, [active, id, loaded, onReady]);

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
      if (!active) flushTitle();
    }, [active, flushTitle]);

    const requestClose = useCallback(() => {
      Keyboard.dismiss();
      flushTitle();
      onClose();
    }, [flushTitle, onClose]);
    useImperativeHandle(ref, () => ({ requestClose }), [requestClose]);

    const retry = error ? requestClose : flushTitle;
    const editable = row !== undefined && !loading && !error;
    const headerState: DocumentSaveState | "opening" = error
      ? "error"
      : editable
        ? saveState
        : "opening";

    return (
      <View style={styles.page}>
        <DocumentHeader
          connection={connection}
          editable={editable}
          onBack={requestClose}
          onRetry={retry}
          onTitleChange={writeTitle}
          onTitleEnd={flushTitle}
          retryLabel={error ? "Back to documents" : "Retry save"}
          state={headerState}
          title={title}
        />
        {error ? (
          <View style={styles.state}>
            <View style={styles.card}>
              <Text selectable style={styles.eyebrow}>
                Convex embedded
              </Text>
              <Text selectable style={styles.stateTitle}>
                Document unavailable
              </Text>
              <Text selectable style={styles.errorCopy}>
                {error}
              </Text>
              <Pressable
                accessibilityRole="button"
                onPress={requestClose}
                style={({ pressed }) => [styles.retry, pressed && styles.retryPressed]}
              >
                <Text style={styles.retryLabel}>Back to documents</Text>
              </Pressable>
            </View>
          </View>
        ) : (
          <View style={styles.state}>
            {saveError ? (
              <Pressable
                accessibilityRole="button"
                onPress={flushTitle}
                style={({ pressed }) => [styles.card, pressed && styles.retryPressed]}
              >
                <Text selectable style={styles.stateTitle}>
                  Title not saved
                </Text>
                <Text selectable style={styles.errorCopy}>
                  {saveError} Tap to retry.
                </Text>
              </Pressable>
            ) : null}
          </View>
        )}
      </View>
    );
  },
);

function DocumentHeader({
  connection,
  editable,
  onBack,
  onRetry,
  onTitleChange,
  onTitleEnd,
  retryLabel,
  state,
  title,
}: {
  connection: ConnectionState;
  editable: boolean;
  onBack: () => void;
  onRetry: () => void;
  onTitleEnd: () => void;
  onTitleChange: (value: string) => void;
  retryLabel: string;
  state: DocumentSaveState | "opening";
  title: string;
}) {
  const status = documentStatus(state, connection);
  const color = statusColor(status.tone);
  return (
    <View style={styles.documentHeader}>
      <Pressable
        accessibilityLabel="Back to documents"
        accessibilityRole="button"
        hitSlop={8}
        onPress={onBack}
        style={({ pressed }) => [styles.headerBack, pressed && styles.headerBackPressed]}
      >
        <Text allowFontScaling={false} style={styles.headerBackLabel}>
          ‹
        </Text>
      </Pressable>
      <TextInput
        accessibilityLabel="Document title"
        autoCapitalize="sentences"
        editable={editable}
        maxLength={90}
        onChangeText={onTitleChange}
        onEndEditing={onTitleEnd}
        onSubmitEditing={onTitleEnd}
        placeholder="Untitled"
        placeholderTextColor={colors.content.tertiary}
        returnKeyType="done"
        selectionColor={colors.accent}
        style={[styles.headerTitleInput, !editable && styles.headerTitleDisabled]}
        value={title}
      />
      {state === "error" ? (
        <Pressable
          accessibilityLabel={retryLabel}
          accessibilityRole="button"
          onPress={onRetry}
          style={({ pressed }) => [
            styles.headerStatus,
            styles.headerStatusActive,
            pressed && styles.headerStatusPressed,
          ]}
        >
          <DocumentStatusContent color={color} label={status.label} />
        </Pressable>
      ) : (
        <View
          accessibilityLabel={status.accessibilityLabel}
          accessibilityLiveRegion="polite"
          accessibilityRole="text"
          accessible
          style={[styles.headerStatus, status.emphasized && styles.headerStatusActive]}
        >
          <DocumentStatusContent color={color} label={status.label} />
        </View>
      )}
    </View>
  );
}

function DocumentStatusContent({ color, label }: { color: string; label: string }) {
  return (
    <>
      <View style={[styles.headerStatusDot, { backgroundColor: color }]} />
      <Text numberOfLines={1} style={styles.headerStatusLabel}>
        {label}
      </Text>
    </>
  );
}

function statusColor(tone: DocumentStatusTone): string {
  if (tone === "error") return colors.content.error;
  if (tone === "idle") return colors.content.tertiary;
  if (tone === "progress") return "#63a8f8";
  if (tone === "warning") return "#e6e2a8";
  return "#b4ec92";
}

function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/**
 * The document's query threw: what it said, shown once the screen opens as a read would have
 * opened it, and a retry that reads it again.
 */
export function DocumentFailure({
  documentId,
  error,
  onClose,
  onReady,
  onRetry,
}: {
  documentId?: string;
  error: unknown;
  onClose: () => void;
  onReady?: (id: string) => void;
  onRetry: () => void;
}) {
  useEffect(() => {
    if (documentId !== undefined) onReady?.(documentId);
  }, [documentId, onReady]);
  return (
    <View style={[styles.page, styles.state]}>
      <View style={styles.card}>
        <Text selectable style={styles.stateTitle}>
          Document unavailable
        </Text>
        <Text selectable style={styles.errorCopy}>
          {errorMessage(error)}
        </Text>
        <Pressable
          accessibilityRole="button"
          onPress={onRetry}
          style={({ pressed }) => [styles.retry, pressed && styles.retryPressed]}
        >
          <Text style={styles.retryLabel}>Open again</Text>
        </Pressable>
        <Pressable
          accessibilityRole="button"
          onPress={onClose}
          style={({ pressed }) => [styles.retry, pressed && styles.retryPressed]}
        >
          <Text style={styles.retryLabel}>Back to documents</Text>
        </Pressable>
      </View>
    </View>
  );
}

const styles = StyleSheet.create({
  page: {
    flex: 1,
    backgroundColor: colors.background.secondary,
  },
  documentHeader: {
    minHeight: 56,
    paddingHorizontal: 12,
    flexDirection: "row",
    alignItems: "center",
    gap: 10,
    backgroundColor: colors.background.secondary,
    borderBottomWidth: StyleSheet.hairlineWidth,
    borderBottomColor: colors.border,
  },
  headerBack: {
    width: 40,
    height: 40,
    alignItems: "center",
    justifyContent: "center",
    borderRadius: 999,
  },
  headerBackPressed: {
    backgroundColor: colors.background.tertiary,
  },
  headerBackLabel: {
    marginTop: -2,
    color: colors.content.primary,
    fontSize: 34,
    fontWeight: "300",
    lineHeight: 40,
  },
  headerTitleInput: {
    minWidth: 0,
    height: 40,
    flex: 1,
    color: colors.content.primary,
    fontSize: 17,
    fontWeight: "600",
    letterSpacing: -0.2,
    lineHeight: 24,
    paddingHorizontal: 0,
    paddingVertical: 0,
  },
  headerTitleDisabled: {
    opacity: 0.82,
  },
  headerStatus: {
    minWidth: 64,
    minHeight: 32,
    paddingHorizontal: 4,
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "flex-end",
    gap: 7,
    borderRadius: 999,
  },
  headerStatusActive: {
    paddingHorizontal: 9,
    backgroundColor: colors.background.tertiary,
  },
  headerStatusPressed: {
    opacity: 0.72,
  },
  headerStatusDot: {
    width: 7,
    height: 7,
    borderRadius: 999,
  },
  headerStatusLabel: {
    color: colors.content.secondary,
    fontSize: 11,
    fontWeight: "600",
  },
  state: {
    flex: 1,
    gap: 12,
    padding: 24,
    backgroundColor: colors.background.secondary,
  },
  card: {
    width: "100%",
    maxWidth: 440,
    gap: 10,
    borderWidth: 1,
    borderColor: colors.border,
    borderRadius: 12,
    backgroundColor: colors.background.secondary,
    padding: 20,
  },
  eyebrow: {
    color: colors.content.tertiary,
    fontSize: 10,
    fontWeight: "600",
    letterSpacing: 1.4,
    textTransform: "uppercase",
  },
  stateTitle: {
    color: colors.content.primary,
    fontSize: 22,
    fontWeight: "600",
  },
  errorCopy: {
    color: colors.content.error,
    fontSize: 13,
    lineHeight: 19,
  },
  retry: {
    alignSelf: "flex-start",
    marginTop: 6,
    borderWidth: 1,
    borderColor: "rgba(255, 255, 255, 0.3)",
    borderRadius: 8,
    backgroundColor: colors.accent,
    paddingHorizontal: 14,
    paddingVertical: 9,
  },
  retryPressed: {
    opacity: 0.78,
  },
  retryLabel: {
    color: colors.content.primary,
    fontSize: 13,
    fontWeight: "600",
  },
});
