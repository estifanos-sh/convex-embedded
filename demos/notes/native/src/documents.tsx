import { api } from "$convex/_generated/api";
import type { Id } from "$convex/_generated/dataModel";
import { useConvexConnectionState, usePaginatedQuery, useQuery } from "convex/react";
import * as Haptics from "expo-haptics";
import { SymbolView } from "expo-symbols";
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
  View,
} from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import {
  type HeaderBarButtonItem,
  ScreenStack,
  ScreenStackHeaderRightView,
  ScreenStackHeaderSearchBarView,
  ScreenStackItem,
  SearchBar,
} from "react-native-screens";

import { pinned as pinnedDocumentsQuery, toggle as togglePinMutation } from "$local/pins";
import { Bodies } from "./bodies";
import type { Body } from "./body";
import { QueryBoundary } from "./boundary";
import { client } from "./client";
import { DocumentFailure, DocumentScreen, type DocumentScreenHandle } from "./document";
import { DocumentRow, type DocumentRowProps, type DocumentSummary } from "./list";
import {
  markFirstRender,
  markListReady,
  markMaterialized,
  markOpenReady,
  markOpenTap,
  usePerfSnapshot,
} from "./perf";
import { StatusPill } from "./pill";
import { useProtocol } from "./protocol";
import { documentStatus } from "./status";
import { palettes, radius, space, type, usePalette, useScheme, type Palette } from "./theme";

type DocumentListItem = Pick<DocumentRowProps, "document" | "opening" | "pinned">;
type ListState = "loading" | "ready";

/** Rows per page of the list; the deployment serves at most 64 documents a page. */
const PAGE_SIZE = 32;

const ios = process.env.EXPO_OS === "ios";
const FAB_SIZE = 56;

function documentKey({ document }: DocumentListItem): string {
  return document._id;
}

/** The document a link names: `convex-embedded-demo://document/<id>` or `…?document=<id>`. */
function linkedDocument(url: string | null | undefined): Id<"pages"> | undefined {
  if (url == null) return undefined;
  const match = /[/?&]document[/=]([^/?&#]+)/.exec(url);
  return match?.[1] === undefined ? undefined : (decodeURIComponent(match[1]) as Id<"pages">);
}

/**
 * The documents list and the document opened over it, as one native stack: UINavigationController
 * on iOS (large title, search under it, the edge swipe back), a fragment stack under a Material
 * toolbar on Android (the back arrow, the system back gesture).
 */
export function DocumentsScreen() {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const insets = useSafeAreaInsets();
  const [creating, setCreating] = React.useState(false);
  const [createError, setCreateError] = React.useState<string | null>(null);
  const [search, setSearch] = React.useState("");
  const [openingDocumentId, setOpeningDocumentId] = React.useState<Id<"pages"> | null>(null);
  const [selectedDocumentId, setSelectedDocumentId] = React.useState<Id<"pages"> | null>(null);
  const [editorVisible, setEditorVisible] = React.useState(false);
  const selectedDocumentIdRef = React.useRef<Id<"pages"> | null>(null);
  const readyDocumentIdRef = React.useRef<Id<"pages"> | null>(null);
  const requestedDocumentIdRef = React.useRef<Id<"pages"> | null>(null);
  const documentScreenRef = React.useRef<DocumentScreenHandle>(null);
  const spaceId = useSpace();
  const [bodies] = React.useState(() => new Bodies());
  React.useEffect(() => () => bodies.close(), [bodies]);
  const body = selectedDocumentId === null ? undefined : bodies.get(selectedDocumentId);

  const openDocument = React.useCallback(
    (id: Id<"pages">) => {
      if (spaceId === undefined) return;
      bodies.open(spaceId, id);
      const alreadyReady =
        selectedDocumentIdRef.current === id && readyDocumentIdRef.current === id;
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
    },
    [bodies, spaceId],
  );
  const showReadyDocument = React.useCallback((id: Id<"pages">) => {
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
    if (creating || spaceId === undefined) return;
    setCreating(true);
    setCreateError(null);
    if (ios) void Haptics.impactAsync(Haptics.ImpactFeedbackStyle.Light);
    try {
      openDocument(
        await client.mutation(api.pages.create, {
          space: spaceId,
          parent: null,
          after: null,
          title: "Untitled",
        }),
      );
    } catch (error: unknown) {
      setCreateError(error instanceof Error ? error.message : "The document could not be created.");
    } finally {
      setCreating(false);
    }
  }, [creating, openDocument, spaceId]);

  const togglePin = React.useCallback(async (documentId: DocumentSummary["_id"]) => {
    try {
      await client.mutation(togglePinMutation, { page: documentId });
    } catch (error: unknown) {
      setCreateError(error instanceof Error ? error.message : "The pin could not be changed.");
    }
  }, []);

  // Android's back reaches the stack only through JavaScript: the opened document leaves as its
  // own back arrow would leave it.
  const documentOpened = editorVisible || openingDocumentId !== null;
  React.useEffect(() => {
    if (!documentOpened) return;
    const subscription = BackHandler.addEventListener("hardwareBackPress", () => {
      requestCloseDocument();
      return true;
    });
    return () => subscription.remove();
  }, [documentOpened, requestCloseDocument]);

  React.useEffect(() => {
    markFirstRender();
  }, []);

  const searchChanged = React.useCallback(
    (event: { nativeEvent: { text: string } }) => setSearch(event.nativeEvent.text),
    [],
  );
  const searchClosed = React.useCallback(() => setSearch(""), []);
  const headerConfig = React.useMemo(
    () => ({
      title: "",
      largeTitle: false,
      backgroundColor: colors.background.primary,
      color: colors.content.primary,
      titleColor: colors.content.primary,
      titleFontFamily: type.family,
      hideShadow: true,
      largeTitleHideShadow: true,
      headerRightBarButtonItems: ios
        ? [
            {
              type: "button" as const,
              accessibilityLabel: "Create document",
              disabled: creating,
              icon: { type: "sfSymbol" as const, name: "square.and.pencil" },
              onPress: () => void createDocument(),
            } satisfies HeaderBarButtonItem,
          ]
        : undefined,
      children: (
        <>
          <ScreenStackHeaderRightView>
            <SyncPill state="saved" />
          </ScreenStackHeaderRightView>
          <ScreenStackHeaderSearchBarView>
            <SearchBar
              autoCapitalize="none"
              barTintColor={ios ? undefined : colors.background.primary}
              headerIconColor={colors.content.primary}
              hintTextColor={colors.content.tertiary}
              onChangeText={searchChanged}
              onClose={searchClosed}
              placeholder="Search documents"
              hideWhenScrolling={false}
              placement="stacked"
              textColor={colors.content.primary}
              tintColor={colors.content.primary}
            />
          </ScreenStackHeaderSearchBarView>
        </>
      ),
    }),
    [colors, createDocument, creating, searchChanged, searchClosed],
  );

  return (
    <ScreenStack style={styles.screen}>
      <ScreenStackItem
        contentStyle={styles.screen}
        headerConfig={headerConfig}
        screenId="documents"
      >
        <DocumentList
          bottomInset={insets.bottom}
          createError={createError}
          creating={creating}
          onCreate={createDocument}
          onOpen={openDocument}
          onTogglePin={togglePin}
          openingDocumentId={openingDocumentId}
          search={search}
          spaceId={spaceId}
        />
        {ios ? null : (
          <View style={[styles.fabWrap, { bottom: space.lg + insets.bottom }]}>
            <Pressable
              accessibilityLabel="Create document"
              accessibilityRole="button"
              android_ripple={{ color: colors.background.hover }}
              disabled={creating}
              onPress={() => void createDocument()}
              style={[styles.fab, creating && styles.buttonDisabled]}
            >
              {creating ? (
                <ActivityIndicator color={colors.content.primary} size="small" />
              ) : (
                <SymbolView
                  name={{ android: "add" }}
                  size={24}
                  tintColor={colors.content.primary}
                />
              )}
            </Pressable>
          </View>
        )}
        {selectedDocumentId !== null ? (
          <QueryBoundary
            key={selectedDocumentId}
            fallback={() => <OpenFailed id={selectedDocumentId} onReady={showReadyDocument} />}
          >
            {body !== undefined ? (
              <DocumentOpener body={body} id={selectedDocumentId} onReady={showReadyDocument} />
            ) : null}
          </QueryBoundary>
        ) : null}
        {__DEV__ || process.env.EXPO_PUBLIC_PERF_HUD === "1" ? (
          <PerfHud bottom={ios ? insets.bottom : insets.bottom + FAB_SIZE + space.lg} />
        ) : null}
      </ScreenStackItem>
      {editorVisible && selectedDocumentId !== null && body !== undefined ? (
        <QueryBoundary
          key={selectedDocumentId}
          fallback={(error, retry) => (
            <DocumentFailure
              documentId={selectedDocumentId}
              error={error}
              onClose={closeDocument}
              onRetry={retry}
            />
          )}
        >
          <DocumentScreen
            body={body}
            documentId={selectedDocumentId}
            onClose={closeDocument}
            ref={documentScreenRef}
          />
        </QueryBoundary>
      ) : null}
    </ScreenStack>
  );
}

type DocumentListProps = {
  bottomInset: number;
  createError: string | null;
  creating: boolean;
  onCreate: () => Promise<void>;
  onOpen: (id: Id<"pages">) => void;
  onTogglePin: (id: Id<"pages">) => Promise<void>;
  openingDocumentId: Id<"pages"> | null;
  search: string;
  spaceId: Id<"spaces"> | undefined;
};

/**
 * The documents, or those a search found, with the pinned first. It alone reads the list's
 * queries, so an answer re-renders the list and not the bar or the document open over it.
 */
const DocumentList = React.memo(function DocumentList({
  bottomInset,
  createError,
  creating,
  onCreate,
  onOpen,
  onTogglePin,
  openingDocumentId,
  search,
  spaceId,
}: DocumentListProps) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const page = usePaginatedQuery(
    api.pages.list,
    spaceId === undefined ? "skip" : { space: spaceId },
    {
      initialNumItems: PAGE_SIZE,
    },
  );
  const searching = search.trim();
  const found = usePaginatedQuery(
    api.pages.search,
    searching === "" || spaceId === undefined ? "skip" : { space: spaceId, query: searching },
    { initialNumItems: PAGE_SIZE },
  );
  const listed = searching === "" ? page : found;
  const query: ListState = page.status === "LoadingFirstPage" ? "loading" : "ready";
  const pinnedDocuments = usePinnedDocuments();
  const pinnedDocumentIds = React.useMemo(
    () => new Set<string>(pinnedDocuments.map((document) => document._id)),
    [pinnedDocuments],
  );
  // Every answer decodes its documents anew: an item whose row shows the same is kept, so the
  // list re-renders only the rows that changed.
  const items = React.useRef(new Map<string, DocumentListItem>());
  const documentRows: DocumentListItem[] = React.useMemo(() => {
    const shown =
      searching !== ""
        ? found.results
        : pinnedDocumentIds.size === 0
          ? page.results
          : [
              ...pinnedDocuments,
              ...page.results.filter((document) => !pinnedDocumentIds.has(document._id)),
            ];
    const held = items.current;
    const next = new Map<string, DocumentListItem>();
    const rows = shown.map((document) => {
      const opening = openingDocumentId === document._id;
      const pinned = pinnedDocumentIds.has(document._id);
      const kept = held.get(document._id);
      const item =
        kept !== undefined &&
        kept.opening === opening &&
        kept.pinned === pinned &&
        kept.document.title === document.title &&
        kept.document.updatedAt === document.updatedAt
          ? kept
          : { document, opening, pinned };
      next.set(document._id, item);
      return item;
    });
    items.current = next;
    return rows;
  }, [
    found.results,
    openingDocumentId,
    page.results,
    pinnedDocumentIds,
    pinnedDocuments,
    searching,
  ]);
  const renderDocument = React.useCallback(
    ({ item }: ListRenderItemInfo<DocumentListItem>) => (
      <DocumentRow {...item} onOpen={onOpen} onTogglePin={onTogglePin} />
    ),
    [onOpen, onTogglePin],
  );
  const loadMore = listed.loadMore;
  const endReached = React.useCallback(() => loadMore(PAGE_SIZE), [loadMore]);
  const empty = documentRows.length === 0;
  const contentContainerStyle = React.useMemo(
    () => [
      empty ? styles.emptyContent : styles.content,
      { paddingBottom: (ios ? space.xxl : 88) + bottomInset },
    ],
    [bottomInset, empty, styles],
  );
  const pinnedCount = searching === "" ? pinnedDocumentIds.size : 0;
  const openingElsewhere = openingDocumentId !== null && !documentRows.some((row) => row.opening);
  const header = React.useMemo(
    () => (
      <View style={styles.listHeader}>
        {pinnedCount > 0 ? (
          <View style={styles.inline}>
            <SymbolView
              name={{ ios: "pin.fill", android: "push_pin" }}
              size={ios ? 11 : 14}
              tintColor={colors.content.tertiary}
            />
            <Text style={styles.caption}>{pinnedCount} pinned on this device</Text>
          </View>
        ) : null}
        {openingElsewhere ? (
          <View style={styles.inline}>
            <ActivityIndicator color={colors.content.secondary} size="small" />
            <Text style={styles.caption}>Opening document…</Text>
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
    ),
    [colors, createError, openingElsewhere, pinnedCount, styles],
  );
  const emptyState = React.useMemo(
    () =>
      searching && query === "ready" ? (
        <View style={styles.state}>
          <Text selectable style={styles.stateTitle}>
            No matching documents
          </Text>
          <Text selectable style={styles.stateCopy}>
            Try a different title.
          </Text>
        </View>
      ) : (
        <QueryState creating={creating} onCreate={onCreate} state={query} />
      ),
    [creating, onCreate, query, searching, styles],
  );
  const loadingMore = listed.status === "LoadingMore" && !empty;
  const footer = React.useMemo(
    () =>
      loadingMore ? (
        <ActivityIndicator color={colors.content.secondary} style={styles.listFooter} />
      ) : undefined,
    [colors, loadingMore, styles],
  );

  React.useEffect(() => {
    if (query === "ready") markListReady();
  }, [query]);

  return (
    <FlatList
      automaticallyAdjustKeyboardInsets
      contentContainerStyle={contentContainerStyle}
      contentInsetAdjustmentBehavior="automatic"
      data={documentRows}
      keyboardDismissMode="on-drag"
      keyboardShouldPersistTaps="handled"
      keyExtractor={documentKey}
      ListHeaderComponent={header}
      ListEmptyComponent={emptyState}
      ListFooterComponent={footer}
      onEndReached={endReached}
      onEndReachedThreshold={0.5}
      renderItem={renderDocument}
      style={styles.list}
    />
  );
});

/** The bar's status pill, which alone reads the connection, so its changes re-render only it. */
function SyncPill({ state }: { state: "saved" }) {
  const connection = useConvexConnectionState();
  const protocol = useProtocol();
  return <StatusPill status={documentStatus(state, connection, protocol)} />;
}

/**
 * Holds the document's read until its first answer and its blocks land, so the screen pushes with
 * the document in it rather than a stand-in; the pushed screen's read of the same query is
 * answered at once.
 */
function DocumentOpener({
  body,
  id,
  onReady,
}: {
  body: Body;
  id: Id<"pages">;
  onReady: (id: Id<"pages">) => void;
}) {
  const blocks = React.useSyncExternalStore(body.loaded.subscribe, body.loaded.get);
  const failed = React.useSyncExternalStore(body.refused.subscribe, body.refused.get);
  if (failed !== undefined) throw failed;
  const loaded = useQuery(api.pages.get, { id }) !== undefined && blocks;
  React.useEffect(() => {
    if (!loaded) return;
    markMaterialized(id);
    onReady(id);
  }, [id, loaded, onReady]);
  return null;
}

/** The read threw: the screen pushes anyway, to show what it said. */
function OpenFailed({ id, onReady }: { id: Id<"pages">; onReady: (id: Id<"pages">) => void }) {
  React.useEffect(() => {
    onReady(id);
  }, [id, onReady]);
  return null;
}

function PerfHud({ bottom }: { bottom: number }) {
  const styles = sheets[useScheme()];
  const snapshot = usePerfSnapshot();
  const open = snapshot.lastOpen;
  return (
    <View pointerEvents="none" style={[styles.perfHud, { bottom: bottom + space.sm }]}>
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
  const pinned = useQuery(pinnedDocumentsQuery, {
    paginationOpts: { numItems: PAGE_SIZE, cursor: null },
  });
  return React.useMemo(() => pinned?.page ?? [], [pinned]);
}

/**
 * The space the list shows: the caller's first, made once the caller has none, until a sidebar
 * chooses among them.
 */
function useSpace(): Id<"spaces"> | undefined {
  const spaces = useQuery(api.spaces.list, { paginationOpts: { numItems: 1, cursor: null } });
  const empty = spaces !== undefined && spaces.page.length === 0;
  const making = React.useRef(false);
  React.useEffect(() => {
    if (!empty || making.current) return;
    making.current = true;
    void client
      .mutation(api.spaces.create, { kind: "shared", title: "Notes" })
      .catch(() => (making.current = false));
  }, [empty]);
  return spaces?.page[0]?.space._id;
}

/** The list's query threw: what it said, and a retry that reads it again. */
export function DocumentsFailure({ error, onRetry }: { error: unknown; onRetry: () => void }) {
  const styles = sheets[useScheme()];
  return (
    <View style={[styles.screen, styles.state]}>
      <Text selectable style={styles.stateTitle}>
        Couldn’t open documents
      </Text>
      <Text selectable style={styles.stateCopy}>
        {error instanceof Error ? error.message : String(error)}
      </Text>
      <ActionButton label="Try again" onPress={onRetry} />
    </View>
  );
}

function QueryState({
  creating,
  onCreate,
  state,
}: {
  creating: boolean;
  onCreate: () => Promise<void>;
  state: ListState;
}) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  if (state === "loading") {
    return (
      <View style={styles.state}>
        <ActivityIndicator color={colors.content.secondary} />
        <Text style={styles.stateCopy}>Opening the embedded store…</Text>
      </View>
    );
  }
  return (
    <View style={styles.state}>
      <SymbolView
        name={{ ios: "square.and.pencil", android: "edit_note" }}
        size={44}
        tintColor={colors.content.tertiary}
      />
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
  const colors = usePalette();
  const styles = sheets[useScheme()];
  return (
    <Pressable
      accessibilityRole="button"
      android_ripple={{ color: colors.background.hover }}
      disabled={disabled}
      onPress={onPress}
      style={({ pressed }) => [
        styles.actionButton,
        ios && pressed && styles.buttonPressed,
        disabled && styles.buttonDisabled,
      ]}
    >
      <Text style={styles.actionButtonLabel}>{label}</Text>
    </Pressable>
  );
}

function sheet(colors: Palette) {
  return StyleSheet.create({
    perfHud: {
      position: "absolute",
      left: 8,
      right: 8,
      padding: 8,
      backgroundColor: "rgba(0, 0, 0, 0.82)",
      borderRadius: 8,
      gap: 3,
      zIndex: 1000,
    },
    perfText: {
      fontFamily: type.family,
      color: "#69f0ae",
      fontSize: 11,
      lineHeight: 15,
      fontVariant: ["tabular-nums"],
    },
    screen: {
      flex: 1,
      backgroundColor: colors.background.primary,
    },
    list: {
      flex: 1,
      backgroundColor: colors.background.primary,
    },
    content: {
      gap: space.sm,
      paddingHorizontal: space.md,
    },
    emptyContent: {
      flexGrow: 1,
      paddingHorizontal: space.md,
    },
    listHeader: {
      gap: space.sm,
      paddingTop: space.xs,
      paddingBottom: space.xs,
    },
    listFooter: {
      paddingVertical: space.md,
    },
    fabWrap: {
      position: "absolute",
      right: space.lg,
    },
    fab: {
      width: FAB_SIZE,
      height: FAB_SIZE,
      alignItems: "center",
      justifyContent: "center",
      overflow: "hidden",
      backgroundColor: colors.accent.base,
      borderRadius: radius.medium,
      elevation: 6,
    },
    buttonPressed: {
      backgroundColor: colors.accent.pressed,
    },
    buttonDisabled: {
      opacity: 0.55,
    },
    errorBanner: {
      padding: space.md,
      backgroundColor: colors.background.error,
      borderRadius: radius.small,
    },
    errorText: {
      fontFamily: type.family,
      color: colors.content.error,
      fontSize: type.size.caption,
      lineHeight: 18,
    },
    inline: {
      flexDirection: "row",
      alignItems: "center",
      gap: 6,
      paddingHorizontal: space.xs,
    },
    caption: {
      fontFamily: type.family,
      color: colors.content.tertiary,
      fontSize: type.size.caption,
    },
    state: {
      flex: 1,
      alignItems: "center",
      justifyContent: "center",
      gap: space.md,
      paddingHorizontal: space.xxl,
      paddingVertical: space.xxxl,
    },
    stateTitle: {
      fontFamily: type.family,
      width: "100%",
      maxWidth: 320,
      color: colors.content.primary,
      fontSize: type.size.title,
      lineHeight: 24,
      fontWeight: "700",
      textAlign: "center",
    },
    stateCopy: {
      fontFamily: type.family,
      width: "100%",
      maxWidth: 340,
      color: colors.content.secondary,
      fontSize: type.size.body,
      lineHeight: 22,
      textAlign: "center",
    },
    actionButton: {
      minHeight: ios ? 46 : 40,
      marginTop: space.sm,
      paddingHorizontal: space.xxl,
      alignItems: "center",
      justifyContent: "center",
      overflow: "hidden",
      backgroundColor: colors.accent.base,
      borderRadius: ios ? radius.small : radius.pill,
      borderCurve: "continuous",
    },
    actionButtonLabel: {
      fontFamily: type.family,
      color: colors.content.primary,
      fontSize: ios ? type.size.body : 14,
      fontWeight: ios ? "700" : "500",
    },
  });
}

const sheets = { light: sheet(palettes.light), dark: sheet(palettes.dark) };
