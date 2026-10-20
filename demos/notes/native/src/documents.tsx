import { api } from "$convex/_generated/api";
import * as Haptics from "expo-haptics";
import * as React from "react";
import {
  ActivityIndicator,
  BackHandler,
  FlatList,
  Keyboard,
  Linking,
  type ListRenderItemInfo,
  Pressable,
  StyleSheet,
  Text,
  TextInput,
  View,
} from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";

import { pinned as pinnedDocumentsQuery, toggle as togglePinMutation } from "$local/pins";
import { Pages, type PagesSnapshot } from "../../lib/pages";
import { client } from "./client";
import { DocumentRow, type DocumentRowProps, type DocumentSummary } from "./list";
import {
  markFirstRender,
  markListReady,
  markOpenReady,
  markOpenTap,
  usePerfSnapshot,
} from "./perf";
import { colors, fontSize, radius, spacing } from "./theme";
import { DocumentScreen, type DocumentScreenHandle } from "./document";

type DocumentListItem = Pick<DocumentRowProps, "document" | "opening" | "pinned">;
type ListState = { status: "loading" } | { status: "error"; error: Error } | { status: "ready" };

/** Rows per page of the list; the deployment serves at most 64 documents a page. */
const PAGE_SIZE = 32;

function documentKey({ document }: DocumentListItem): string {
  return document._id;
}

/** The document a link names: `convex-embedded-demo://document/<id>` or `…?document=<id>`. */
function linkedDocument(url: string | null | undefined): string | undefined {
  if (url == null) return undefined;
  const match = /[/?&]document[/=]([^/?&#]+)/.exec(url);
  return match?.[1] === undefined ? undefined : decodeURIComponent(match[1]);
}

export function DocumentsScreen() {
  const insets = useSafeAreaInsets();
  const [creating, setCreating] = React.useState(false);
  const [createError, setCreateError] = React.useState<string | null>(null);
  const [search, setSearch] = React.useState("");
  const [attempt, setAttempt] = React.useState(0);
  const retry = React.useCallback(() => setAttempt((value) => value + 1), []);
  const documentPages = React.useMemo(
    () =>
      new Pages<DocumentSummary>(
        (paginationOpts) => client.watch(api.documents.list, { paginationOpts }),
        PAGE_SIZE,
        (document) => document._id,
      ),
    // A retry opens the pages again.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [attempt],
  );
  const page = usePages(documentPages);
  const searching = search.trim();
  const searchPages = React.useMemo(
    () =>
      searching === ""
        ? null
        : new Pages<DocumentSummary>(
            (paginationOpts) =>
              client.watch(api.documents.search, { query: searching, paginationOpts }),
            PAGE_SIZE,
            (document) => document._id,
          ),
    [searching],
  );
  const found = usePages(searchPages ?? documentPages);
  const query: ListState =
    page.error !== undefined
      ? {
          status: "error",
          error:
            page.error instanceof Error
              ? page.error
              : new Error("The documents could not be read."),
        }
      : page.status === "LoadingFirstPage"
        ? { status: "loading" }
        : { status: "ready" };
  const pinnedDocuments = usePinnedDocuments();
  const pinnedDocumentIds = React.useMemo(
    () => new Set<string>(pinnedDocuments.map((document) => document._id)),
    [pinnedDocuments],
  );
  const [openingDocumentId, setOpeningDocumentId] = React.useState<string | null>(null);
  const [selectedDocumentId, setSelectedDocumentId] = React.useState<string | null>(null);
  const [editorVisible, setEditorVisible] = React.useState(false);
  const selectedDocumentIdRef = React.useRef<string | null>(null);
  const readyDocumentIdRef = React.useRef<string | null>(null);
  const requestedDocumentIdRef = React.useRef<string | null>(null);
  const documentScreenRef = React.useRef<DocumentScreenHandle>(null);

  const openDocument = React.useCallback((id: string) => {
    const alreadyReady = selectedDocumentIdRef.current === id && readyDocumentIdRef.current === id;
    selectedDocumentIdRef.current = id;
    setSelectedDocumentId(id);
    if (alreadyReady) {
      requestedDocumentIdRef.current = null;
      setOpeningDocumentId(null);
      setEditorVisible(true);
      return;
    }
    readyDocumentIdRef.current = null;
    requestedDocumentIdRef.current = id;
    markOpenTap(id);
    setOpeningDocumentId(id);
    setEditorVisible(false);
  }, []);
  const showReadyDocument = React.useCallback((id: string) => {
    if (selectedDocumentIdRef.current !== id) return;
    readyDocumentIdRef.current = id;
    if (requestedDocumentIdRef.current !== id) return;
    requestedDocumentIdRef.current = null;
    markOpenReady(id);
    setOpeningDocumentId(null);
    setEditorVisible(true);
  }, []);
  const closeDocument = React.useCallback(() => {
    Keyboard.dismiss();
    requestedDocumentIdRef.current = null;
    setOpeningDocumentId(null);
    setEditorVisible(false);
  }, []);
  const requestCloseDocument = React.useCallback(() => {
    const editor = documentScreenRef.current;
    if (editor) {
      editor.requestClose();
      return;
    }
    closeDocument();
  }, [closeDocument]);

  React.useEffect(() => {
    const follow = (url: string | null | undefined) => {
      const id = linkedDocument(url);
      if (id !== undefined) openDocument(id);
    };
    void Linking.getInitialURL().then(follow);
    const subscription = Linking.addEventListener("url", ({ url }) => follow(url));
    return () => subscription.remove();
  }, [openDocument]);

  const createDocument = React.useCallback(async () => {
    if (creating) return;
    setCreating(true);
    setCreateError(null);
    if (process.env.EXPO_OS === "ios") {
      void Haptics.impactAsync(Haptics.ImpactFeedbackStyle.Light);
    }
    try {
      const document = await client.mutation(api.documents.write, {});
      openDocument(document._id);
    } catch (error: unknown) {
      setCreateError(error instanceof Error ? error.message : "The document could not be created.");
    } finally {
      setCreating(false);
    }
  }, [creating, openDocument]);

  const togglePin = React.useCallback(async (documentId: DocumentSummary["_id"]) => {
    if (process.env.EXPO_OS === "ios") void Haptics.selectionAsync();
    try {
      await client.mutation(togglePinMutation, { documentId });
    } catch (error: unknown) {
      setCreateError(error instanceof Error ? error.message : "The pin could not be changed.");
    }
  }, []);

  const documentOpened = editorVisible || openingDocumentId !== null;
  React.useEffect(() => {
    if (!documentOpened) return;
    const subscription = BackHandler.addEventListener("hardwareBackPress", () => {
      requestCloseDocument();
      return true;
    });
    return () => subscription.remove();
  }, [documentOpened, requestCloseDocument]);

  const documentRows: DocumentListItem[] = React.useMemo(() => {
    const shown =
      searchPages !== null
        ? found.results
        : pinnedDocumentIds.size === 0
          ? page.results
          : [
              ...pinnedDocuments,
              ...page.results.filter((document) => !pinnedDocumentIds.has(document._id)),
            ];
    return shown.map((document) => ({
      document,
      opening: openingDocumentId === document._id,
      pinned: pinnedDocumentIds.has(document._id),
    }));
  }, [
    found.results,
    openingDocumentId,
    page.results,
    pinnedDocumentIds,
    pinnedDocuments,
    searchPages,
  ]);
  const renderDocument = React.useCallback(
    ({ item }: ListRenderItemInfo<DocumentListItem>) => (
      <DocumentRow {...item} onOpen={openDocument} onTogglePin={togglePin} />
    ),
    [openDocument, togglePin],
  );

  React.useEffect(() => {
    markFirstRender();
  }, []);

  React.useEffect(() => {
    if (query.status === "ready") markListReady();
  }, [query.status]);

  return (
    <>
      <View style={styles.screen}>
        <View
          style={[
            editorVisible ? styles.editorNavigationBar : styles.listNavigationBar,
            { height: insets.top + (editorVisible ? 0 : spacing.sm) },
          ]}
        />
        <View style={styles.contentArea}>
          <View
            accessibilityElementsHidden={!editorVisible}
            importantForAccessibility={editorVisible ? "auto" : "no-hide-descendants"}
            onAccessibilityEscape={() => {
              requestCloseDocument();
            }}
            pointerEvents={editorVisible ? "auto" : "none"}
            style={styles.editorLayer}
          >
            <DocumentScreen
              active={editorVisible || openingDocumentId === selectedDocumentId}
              documentId={selectedDocumentId ?? undefined}
              onClose={closeDocument}
              onReady={showReadyDocument}
              ref={documentScreenRef}
            />
          </View>
          <View
            accessibilityElementsHidden={editorVisible}
            importantForAccessibility={editorVisible ? "no-hide-descendants" : "auto"}
            pointerEvents={editorVisible ? "none" : "auto"}
            style={[styles.listLayer, editorVisible && styles.listLayerHidden]}
          >
            <FlatList
              contentInsetAdjustmentBehavior="never"
              contentContainerStyle={
                documentRows.length === 0 ? styles.emptyContent : styles.content
              }
              data={documentRows}
              keyboardDismissMode="on-drag"
              keyboardShouldPersistTaps="handled"
              keyExtractor={documentKey}
              ListHeaderComponent={
                <View style={styles.listHeader}>
                  <TextInput
                    accessibilityLabel="Search documents"
                    autoCapitalize="none"
                    autoCorrect={false}
                    clearButtonMode="while-editing"
                    onChangeText={setSearch}
                    placeholder="Search documents"
                    placeholderTextColor={colors.content.tertiary}
                    returnKeyType="search"
                    style={styles.searchInput}
                    value={search}
                  />
                  {pinnedDocumentIds.size > 0 ? (
                    <Text style={styles.pinnedCount}>
                      {pinnedDocumentIds.size} pinned on this device
                    </Text>
                  ) : null}
                  {openingDocumentId !== null && !documentRows.some((row) => row.opening) ? (
                    <View style={styles.openingLink}>
                      <ActivityIndicator color={colors.accent} size="small" />
                      <Text style={styles.pinnedCount}>Opening document…</Text>
                    </View>
                  ) : null}
                  {createError ? (
                    <View accessibilityRole="alert" style={styles.errorBanner}>
                      <Text selectable style={styles.errorText}>
                        {createError}
                      </Text>
                    </View>
                  ) : null}
                </View>
              }
              ListEmptyComponent={
                searching && query.status === "ready" ? (
                  <View style={styles.state}>
                    <Text selectable style={styles.stateTitle}>
                      No matching documents
                    </Text>
                    <Text selectable style={styles.stateCopy}>
                      Try a different title.
                    </Text>
                  </View>
                ) : (
                  <QueryState
                    creating={creating}
                    onCreate={createDocument}
                    onRetry={retry}
                    state={query}
                  />
                )
              }
              ListFooterComponent={
                page.status === "LoadingMore" && documentRows.length > 0 ? (
                  <ActivityIndicator color={colors.accent} style={styles.listFooter} />
                ) : undefined
              }
              onEndReached={(searchPages ?? documentPages).loadMore}
              onEndReachedThreshold={0.5}
              renderItem={renderDocument}
              style={styles.list}
            />
            <View
              pointerEvents="box-none"
              style={[styles.fabWrap, { bottom: Math.max(20, insets.bottom + 16) }]}
            >
              <Pressable
                accessibilityLabel="Create document"
                accessibilityRole="button"
                disabled={creating}
                hitSlop={8}
                onPress={() => void createDocument()}
                style={({ pressed }) => [
                  styles.fab,
                  pressed && styles.buttonPressed,
                  creating && styles.buttonDisabled,
                ]}
              >
                {creating ? (
                  <ActivityIndicator color={colors.content.primary} size="small" />
                ) : (
                  <Text style={styles.headerButtonLabel}>+</Text>
                )}
              </Pressable>
            </View>
          </View>
          {__DEV__ || process.env.EXPO_PUBLIC_PERF_HUD === "1" ? <PerfHud /> : null}
        </View>
      </View>
    </>
  );
}

function PerfHud() {
  const snapshot = usePerfSnapshot();
  const open = snapshot.lastOpen;
  return (
    <View pointerEvents="none" style={styles.perfHud}>
      <Text style={styles.perfText}>
        JS→store {snapshot.jsStartToStoreMs === null ? "…" : `${snapshot.jsStartToStoreMs}ms`} ·
        render {snapshot.jsStartToRenderMs === null ? "…" : `${snapshot.jsStartToRenderMs}ms`} ·
        →list {snapshot.jsStartToListMs === null ? "…" : `${snapshot.jsStartToListMs}ms`}
      </Text>
      {open ? (
        <Text style={styles.perfText}>
          open {open.warm ? "(warm)" : "(cold)"} …{open.id.slice(-4)}: tap→data{" "}
          {open.tapToMaterializedMs === null ? "?" : `${open.tapToMaterializedMs}ms`} · data→editor{" "}
          {open.materializedToReadyMs === null ? "?" : `${open.materializedToReadyMs}ms`} · total{" "}
          {open.totalMs}ms
        </Text>
      ) : (
        <Text style={styles.perfText}>tap a document to measure open cost</Text>
      )}
    </View>
  );
}

function usePinnedDocuments(): readonly DocumentSummary[] {
  const [pinned, setPinned] = React.useState<readonly DocumentSummary[]>([]);

  React.useEffect(() => {
    const watch = client.watch(pinnedDocumentsQuery, {});
    const read = () => {
      try {
        setPinned(watch.localQueryResult() ?? []);
      } catch {
        setPinned([]);
      }
    };
    const unsubscribe = watch.onUpdate(read);
    read();
    return unsubscribe;
  }, []);

  return pinned;
}

function usePages<Item>(pages: Pages<Item>): PagesSnapshot<Item> {
  const read = React.useCallback(() => pages.snapshot, [pages]);
  return React.useSyncExternalStore(pages.subscribe, read, read);
}

function QueryState({
  creating,
  onCreate,
  onRetry,
  state,
}: {
  creating: boolean;
  onCreate: () => Promise<void>;
  onRetry: () => void;
  state: ListState;
}) {
  if (state.status === "loading") {
    return (
      <View style={styles.state}>
        <ActivityIndicator color={colors.accent} />
        <Text style={styles.stateCopy}>Opening the embedded store…</Text>
      </View>
    );
  }
  if (state.status === "error") {
    return (
      <View style={styles.state}>
        <Text selectable style={styles.stateTitle}>
          Couldn’t open documents
        </Text>
        <Text selectable style={styles.stateCopy}>
          {state.error.message}
        </Text>
        <ActionButton label="Try again" onPress={onRetry} />
      </View>
    );
  }
  return (
    <View style={styles.state}>
      <View style={styles.emptyIcon}>
        <Text style={styles.emptyIconLabel}>✦</Text>
      </View>
      <Text selectable style={styles.stateTitle}>
        Your workspace is ready
      </Text>
      <Text selectable style={styles.stateCopy}>
        Create a document. Changes are stored instantly and remain available offline.
      </Text>
      <ActionButton
        disabled={creating}
        label={creating ? "Creating…" : "Create document"}
        onPress={() => void onCreate()}
      />
    </View>
  );
}

function ActionButton({
  disabled = false,
  label,
  onPress,
}: {
  disabled?: boolean;
  label: string;
  onPress: () => void;
}) {
  return (
    <Pressable
      accessibilityRole="button"
      disabled={disabled}
      onPress={onPress}
      style={({ pressed }) => [
        styles.actionButton,
        pressed && styles.buttonPressed,
        disabled && styles.buttonDisabled,
      ]}
    >
      <Text style={styles.actionButtonLabel}>{label}</Text>
    </Pressable>
  );
}

const styles = StyleSheet.create({
  perfHud: {
    position: "absolute",
    left: 8,
    right: 8,
    bottom: 8,
    padding: 8,
    backgroundColor: "rgba(0, 0, 0, 0.82)",
    borderRadius: 8,
    gap: 3,
    zIndex: 1000,
  },
  perfText: {
    color: "#69f0ae",
    fontSize: 11,
    lineHeight: 15,
    fontVariant: ["tabular-nums"],
  },
  screen: {
    flex: 1,
    backgroundColor: colors.background.primary,
  },
  editorNavigationBar: {
    backgroundColor: colors.background.secondary,
  },
  listNavigationBar: {
    backgroundColor: colors.background.primary,
  },
  contentArea: {
    flex: 1,
  },
  list: {
    flex: 1,
    backgroundColor: colors.background.primary,
  },
  editorLayer: {
    ...StyleSheet.absoluteFill,
    backgroundColor: colors.background.secondary,
  },
  listLayer: {
    ...StyleSheet.absoluteFill,
    backgroundColor: colors.background.primary,
  },
  listLayerHidden: {
    opacity: 0,
  },
  content: {
    gap: spacing.sm,
    paddingHorizontal: spacing.md,
    paddingBottom: 112,
  },
  emptyContent: {
    flexGrow: 1,
    paddingHorizontal: spacing.md,
    paddingBottom: 112,
  },
  listHeader: {
    gap: spacing.sm,
    paddingBottom: spacing.sm,
  },
  listFooter: {
    paddingVertical: spacing.md,
  },
  searchInput: {
    minHeight: 44,
    color: colors.content.primary,
    backgroundColor: colors.background.secondary,
    borderWidth: 1,
    borderColor: colors.border,
    borderRadius: radius.lg,
    borderCurve: "continuous",
    paddingHorizontal: spacing.md,
    fontSize: 16,
  },
  fabWrap: {
    position: "absolute",
    right: spacing.xl,
  },
  fab: {
    width: 52,
    height: 52,
    alignItems: "center",
    justifyContent: "center",
    overflow: "hidden",
    backgroundColor: colors.accent,
    borderWidth: 1,
    borderColor: "rgba(255, 255, 255, 0.3)",
    borderRadius: radius.full,
    borderCurve: "continuous",
    boxShadow: "0 8px 24px rgba(0, 0, 0, 0.28)",
  },
  headerButtonLabel: {
    color: colors.content.primary,
    fontSize: 26,
    fontWeight: "400",
    lineHeight: 28,
  },
  buttonPressed: {
    backgroundColor: colors.accentPressed,
    opacity: 0.9,
  },
  buttonDisabled: {
    opacity: 0.55,
  },
  errorBanner: {
    marginBottom: spacing.md,
    padding: spacing.md,
    backgroundColor: colors.background.error,
    borderRadius: radius.md,
  },
  errorText: {
    color: colors.content.error,
    fontSize: fontSize.caption,
    lineHeight: 18,
  },
  openingLink: {
    flexDirection: "row",
    alignItems: "center",
    gap: spacing.sm,
  },
  pinnedCount: {
    color: colors.content.tertiary,
    fontSize: fontSize.caption,
  },
  state: {
    flex: 1,
    alignItems: "center",
    justifyContent: "center",
    gap: spacing.md,
    paddingHorizontal: spacing.xxl,
    paddingVertical: spacing.xxxl,
  },
  stateTitle: {
    width: "100%",
    maxWidth: 320,
    color: colors.content.primary,
    fontSize: fontSize.title,
    lineHeight: 24,
    fontWeight: "700",
    textAlign: "center",
  },
  stateCopy: {
    width: "100%",
    maxWidth: 340,
    color: colors.content.secondary,
    fontSize: fontSize.body,
    lineHeight: 22,
    textAlign: "center",
  },
  emptyIcon: {
    width: 64,
    height: 64,
    alignItems: "center",
    justifyContent: "center",
    backgroundColor: colors.background.secondary,
    borderWidth: 1,
    borderColor: colors.border,
    borderRadius: radius.xl,
  },
  emptyIconLabel: {
    color: colors.accent,
    fontSize: 30,
  },
  actionButton: {
    minHeight: 46,
    marginTop: spacing.sm,
    paddingHorizontal: spacing.xl,
    alignItems: "center",
    justifyContent: "center",
    backgroundColor: colors.accent,
    borderRadius: radius.md,
  },
  actionButtonLabel: {
    color: colors.content.primary,
    fontSize: fontSize.body,
    fontWeight: "700",
  },
});
