import { api } from "$convex/_generated/api";
import type { Id } from "$convex/_generated/dataModel";
import { createTextField, type TextFieldWriter } from "@estifanos-sh/convex-embedded/text";
import { Redirect, useLocalSearchParams } from "expo-router";
import { forwardRef, useCallback, useEffect, useImperativeHandle, useRef, useState } from "react";
import { AppState, Keyboard, Pressable, StyleSheet, Text, TextInput, View } from "react-native";

import { client } from "@/src/client";
import { useEmbeddedConnectionState } from "@/src/connection";
import { markMaterialized } from "@/src/perf";
import { openQuerySubscription } from "@/src/subscription";
import { documentStatus, type DocumentStatusTone } from "@/src/status";
import { colors } from "@/src/theme";
import { titleFieldOptions, titleSpliceArgs } from "@/src/title";
import type { DocumentSaveState, DocumentSnapshot } from "@/src/types";

const materializedIdPrefix = "documents|";

function documentOpen(
  id: string,
  signal: AbortSignal,
  onUpdate: (document: DocumentSnapshot | null) => void,
): { close: () => void; result: Promise<DocumentSnapshot> } {
  const subscription = openQuerySubscription(
    client,
    api.documents.read,
    { id: id as Id<"documents"> },
    {
      accept: (value) => value[0] !== undefined && value[0]._id.startsWith(materializedIdPrefix),
      onUpdate: (value) => onUpdate(value[0] ? documentSnapshot(value[0]) : null),
      signal,
      timeoutMessage: "This document could not be downloaded to embedded storage.",
      timeoutMs: 15_000,
    },
  );
  return {
    close: subscription.close,
    result: subscription.result.then((documents) => {
      const document = documents[0];
      if (!document) throw new Error("This document is no longer available.");
      return documentSnapshot(document);
    }),
  };
}

function documentSnapshot(document: { _id: Id<"documents">; title: string }): DocumentSnapshot {
  return { id: document._id, title: document.title };
}

export default function DocumentRoute() {
  const params = useLocalSearchParams<{ id?: string | string[] }>();
  const id = Array.isArray(params.id) ? params.id[0] : params.id;
  if (!id) return <Redirect href="/" />;
  return <Redirect href={{ pathname: "/", params: { document: id } }} />;
}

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
    const connection = useEmbeddedConnectionState();
    const [document, setDocument] = useState<DocumentSnapshot | null>(null);
    const [error, setError] = useState<string | null>(null);
    const [loading, setLoading] = useState(true);
    const [title, setTitle] = useState("");
    const [saveState, setSaveState] = useState<DocumentSaveState>("saved");
    const [saveError, setSaveError] = useState<string | null>(null);
    const documentRef = useRef<DocumentSnapshot | null>(null);
    const loadedDocumentIdRef = useRef<string | null>(null);
    const readAbortRef = useRef<AbortController | null>(null);
    const readGenerationRef = useRef(0);
    const readSubscriptionRef = useRef<(() => void) | null>(null);
    const titleFieldRef = useRef<TextFieldWriter | null>(null);
    const settlingRef = useRef(false);

    const watchSettle = useCallback(() => {
      const field = titleFieldRef.current;
      if (!field || settlingRef.current) return;
      if (!field.isDirty && !field.isSettling) return;
      settlingRef.current = true;
      void field
        .settle()
        .then(
          () => {
            setSaveState("saved");
            setSaveError(null);
          },
          (reason: unknown) => {
            setSaveState("error");
            setSaveError(errorMessage(reason));
          },
        )
        .finally(() => {
          settlingRef.current = false;
        });
    }, []);

    const applyDocumentUpdate = useCallback(
      (generation: number, value: DocumentSnapshot | null) => {
        if (readGenerationRef.current !== generation) return;
        if (value === null) {
          documentRef.current = null;
          setDocument(null);
          setError("This document is no longer available.");
          return;
        }

        documentRef.current = value;
        loadedDocumentIdRef.current = value.id;
        setDocument(value);
        const field = titleFieldRef.current;
        if (!field) {
          setTitle(value.title);
          return;
        }
        // A concurrent title splice arrives as a new authoritative baseline; a local edit that has
        // not converged yet keeps the input it owns and rebases onto the value that arrived.
        field.adopt(value.title);
        if (field.isDirty) {
          watchSettle();
          return;
        }
        setTitle(value.title);
      },
      [watchSettle],
    );

    const closeDocumentRead = useCallback(() => {
      readGenerationRef.current += 1;
      readAbortRef.current?.abort();
      readAbortRef.current = null;
      readSubscriptionRef.current?.();
      readSubscriptionRef.current = null;
    }, []);

    const read = useCallback(() => {
      const generation = readGenerationRef.current + 1;
      readGenerationRef.current = generation;
      readAbortRef.current?.abort();
      readSubscriptionRef.current?.();
      readSubscriptionRef.current = null;
      const readAbort = new AbortController();
      readAbortRef.current = readAbort;
      setSaveState("saved");
      setSaveError(null);
      if (!id) {
        setDocument(null);
        setError("This document link is missing an id.");
        setLoading(false);
        return;
      }

      setLoading(true);
      setError(null);
      const subscription = documentOpen(id, readAbort.signal, (value) =>
        applyDocumentUpdate(generation, value),
      );
      readSubscriptionRef.current = subscription.close;
      void subscription.result
        .then((value) => {
          if (readGenerationRef.current !== generation) {
            subscription.close();
            return;
          }
          markMaterialized(id);
          loadedDocumentIdRef.current = value.id;
          documentRef.current = value;
          setTitle(value.title);
          setDocument(value);
          onReady?.(id);
        })
        .catch((reason: unknown) => {
          if (readGenerationRef.current === generation && !isAbortError(reason)) {
            setError(errorMessage(reason));
            onReady?.(id);
          }
        })
        .finally(() => {
          if (readGenerationRef.current === generation) setLoading(false);
        });
    }, [applyDocumentUpdate, id, onReady]);

    const retainDocumentRead = useCallback(() => {
      if (!id) return;
      const generation = readGenerationRef.current + 1;
      readGenerationRef.current = generation;
      readAbortRef.current?.abort();
      readSubscriptionRef.current?.();
      const readAbort = new AbortController();
      readAbortRef.current = readAbort;
      const subscription = documentOpen(id, readAbort.signal, (value) =>
        applyDocumentUpdate(generation, value),
      );
      readSubscriptionRef.current = subscription.close;
      void subscription.result
        .then(() => {
          if (readGenerationRef.current === generation) onReady?.(id);
        })
        .catch((reason: unknown) => {
          if (readGenerationRef.current === generation && !isAbortError(reason)) {
            setError(errorMessage(reason));
          }
        });
    }, [applyDocumentUpdate, id, onReady]);

    useEffect(() => {
      if (!active || !id) {
        closeDocumentRead();
        return;
      }
      if (loadedDocumentIdRef.current === id) {
        retainDocumentRead();
      } else {
        read();
      }
      return closeDocumentRead;
    }, [active, closeDocumentRead, id, read, retainDocumentRead]);

    const openedDocumentId = document?.id;
    useEffect(() => {
      if (openedDocumentId === undefined) return;
      const rowId = openedDocumentId as Id<"documents">;
      const field = createTextField(
        titleFieldOptions({
          read: () => documentRef.current?.title ?? "",
          write: async (splice, base) =>
            await client.mutation(api.documents.write, titleSpliceArgs(rowId, splice, base)),
          onWriteStart: () => {
            setSaveState("saving");
            setSaveError(null);
          },
        }),
      );
      titleFieldRef.current = field;
      return () => {
        field.close();
        titleFieldRef.current = null;
      };
    }, [openedDocumentId]);

    const writeTitle = useCallback(
      (value: string) => {
        setTitle(value);
        const field = titleFieldRef.current;
        if (!field) return;
        setSaveState("dirty");
        setSaveError(null);
        field.queue(value);
        watchSettle();
      },
      [watchSettle],
    );

    const flushTitle = useCallback(() => {
      titleFieldRef.current?.flush();
      watchSettle();
    }, [watchSettle]);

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

    const retry = useCallback(() => {
      if (error) {
        read();
        return;
      }
      flushTitle();
    }, [error, flushTitle, read]);

    const switchingDocument = document !== null && document.id !== id;
    const editable = Boolean(document) && !loading && !switchingDocument && !error;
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
          retryLabel={error ? "Retry opening document" : "Retry save"}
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
                onPress={read}
                style={({ pressed }) => [styles.retry, pressed && styles.retryPressed]}
              >
                <Text style={styles.retryLabel}>Open again</Text>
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
            <View style={styles.card}>
              <Text selectable style={styles.eyebrow}>
                Body
              </Text>
              <Text selectable style={styles.stateTitle}>
                Not editable on Expo yet
              </Text>
              <Text selectable style={styles.stateCopy}>
                {bodyUnavailableCopy}
              </Text>
            </View>
          </View>
        )}
      </View>
    );
  },
);

const bodyUnavailableCopy =
  "documents.body is an e.loro() structural document. Reading or editing it needs a real " +
  "loro-crdt LoroDoc in the process that owns the embedded client, and this app's JavaScript " +
  "engine has no WebAssembly, so client.loro(...) cannot open it here. The title above is this " +
  "row's collaborative e.text() field and its edits are durable.";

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
  connection: ReturnType<typeof useEmbeddedConnectionState>;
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

function isAbortError(error: unknown): boolean {
  return error instanceof Error && error.name === "AbortError";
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
  stateCopy: {
    color: colors.content.secondary,
    fontSize: 13,
    lineHeight: 19,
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
