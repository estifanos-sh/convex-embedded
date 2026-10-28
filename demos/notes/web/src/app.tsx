import {
  lazy,
  memo,
  Suspense,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import type { ReactElement, RefObject } from "react";
import {
  ArrowLeft,
  CircleCheck,
  Cloud,
  CloudOff,
  CloudUpload,
  FileText,
  History,
  Loader2,
  Paperclip,
  Pin,
  Plus,
  Search,
  Trash2,
  TriangleAlert,
  X,
} from "lucide-react";

import {
  useConvexConnectionState,
  usePaginatedQuery,
  useQuery,
  type PaginationStatus,
} from "convex/react";

import { api } from "~convex/_generated/api";
import type { DocumentSummary } from "~convex/documents";
import type { Id } from "~convex/_generated/dataModel";
import { attach as attachFile } from "~local/attachments";
import { pinned as pinnedDocumentsQuery, toggle as togglePinMutation } from "~local/pins";
import type { EditorPaneHandle } from "./editor-pane";
import { DocumentRow } from "./document-row";
import type { EditorStatus } from "./lib/body";
import { client, session } from "./lib/client";
import { revisionSections } from "./lib/revisions";
import { DocumentMeta } from "./document-meta";
import { RevisionsPanel } from "./revisions-panel";
import { SignInBar, useSession } from "./sign-in";
import { Title } from "../../lib/title";

const embeddedFilePath = "/__convex_embedded/file/";
type UploadNotice = {
  fileName: string;
  phase: "queued" | "local" | "syncing" | "synced" | "failed";
  token?: string;
};

const reselectGraceMs = 1_500;
const noSubscription = () => {};
/** Rows per page of the list; the deployment serves at most 64 documents a page. */
const pageSize = 32;
const EditorPane = lazy(async () => await import("./editor-pane"));

export function App(): ReactElement {
  const [selectedDocumentId, setSelectedDocumentId] = useState<Id<"documents"> | null>(null);
  const selectedDocumentIdRef = useRef(selectedDocumentId);
  selectedDocumentIdRef.current = selectedDocumentId;
  const [appError, setAppError] = useState<string | null>(null);
  const reportError = useCallback((message: string) => setAppError(message), []);
  const reportCaught = useCallback((error: unknown) => setAppError(errorMessage(error)), []);
  const [uploadNotice, setUploadNotice] = useState<UploadNotice | null>(null);
  const uploadNoticeRef = useRef<UploadNotice | null>(null);
  const uploadVerifyRef = useRef<string | null>(null);
  const documentPanelRef = useRef<HTMLElement | null>(null);
  const writeUploadNotice = useCallback((notice: UploadNotice | null) => {
    uploadNoticeRef.current = notice;
    setUploadNotice(notice);
  }, []);
  const uploadFile = useCallback(
    async (file: File): Promise<string> => {
      uploadVerifyRef.current = null;
      const documentId = selectedDocumentIdRef.current;
      if (documentId === null) throw new Error("Choose a document before attaching a file.");
      if (file.size > 8 * 1024 * 1024) throw new Error("Choose a file smaller than 8 MB.");
      writeUploadNotice({ fileName: file.name, phase: "queued" });
      try {
        const token = await client.action(attachFile, {
          bytes: await file.arrayBuffer(),
          contentType: file.type || "application/octet-stream",
          documentId,
          name: file.name,
          token: crypto.randomUUID(),
        });
        writeUploadNotice({ fileName: file.name, phase: "local", token });
        return `${embeddedFilePath}${encodeURIComponent(token)}`;
      } catch (error) {
        writeUploadNotice({ fileName: file.name, phase: "failed" });
        throw error;
      }
    },
    [writeUploadNotice],
  );
  const resolveFileUrl = useCallback(async (url: string) => {
    const token = embeddedFileToken(url);
    if (token === null) return url;
    const resolved = await client.query(api.files.resolve, { token });
    if (resolved !== null && isLocalFileUrl(resolved)) return resolved;
    const hosted = new URL("/attachment", globalThis.location.origin);
    hosted.searchParams.set("token", token);
    return hosted.href;
  }, []);

  const editorPaneRef = useRef<EditorPaneHandle | null>(null);
  const [bodyReopenNonce, setBodyReopenNonce] = useState(0);
  const [bodyStatus, setBodyStatus] = useState<EditorStatus | null>(null);
  const [mobilePane, setMobilePane] = useState<"documents" | "document">("documents");
  const sessionState = useSession(session);
  const [searchQuery, setSearchQuery] = useState("");
  const documentsPage = usePaginatedQuery(api.documents.list, {}, { initialNumItems: pageSize });
  const searchText = searchQuery.trim();
  const searching = searchText !== "";
  const searchPage = usePaginatedQuery(
    api.documents.search,
    searching ? { query: searchText } : "skip",
    { initialNumItems: pageSize },
  );
  const listedPage = searching ? searchPage : documentsPage;
  const documentsQuery: ListQuery =
    documentsPage.status === "LoadingFirstPage" ? "loading" : "ready";
  const selectedDocumentRows = useQuery(
    api.documents.read,
    selectedDocumentId === null ? "skip" : { id: selectedDocumentId },
  );
  const pinned = useQuery(pinnedDocumentsQuery);
  const pinnedDocuments = useMemo(() => pinned ?? [], [pinned]);
  const pinnedIds = useMemo(
    () => new Set(pinnedDocuments.map((document) => document._id)),
    [pinnedDocuments],
  );
  const togglePin = useCallback(async (documentId: Id<"documents">) => {
    try {
      await client.mutation(togglePinMutation, { documentId });
    } catch (error) {
      setAppError(errorMessage(error));
    }
  }, []);
  const selectDocument = useCallback((documentId: Id<"documents">) => {
    if (uploadNoticeRef.current?.phase === "queued") return;
    setSelectedDocumentId(documentId);
    setMobilePane("document");
  }, []);
  const [createdFallback, setCreatedFallback] = useState<DocumentSummary | null>(null);
  const [historyOpen, setHistoryOpen] = useState(false);
  const [deleteOpen, setDeleteOpen] = useState(false);
  const [deleteBusy, setDeleteBusy] = useState(false);
  const [selectedHistoryRevId, setSelectedHistoryRevId] = useState<string | null>(null);
  const [historyBusy, setHistoryBusy] = useState(false);
  const titlesRef = useRef(new Map<Id<"documents">, Title>());
  const titleRef = useRef<Title | null>(null);
  const snapshotPendingRef = useRef(false);
  const documents = useMemo(
    () =>
      pinnedIds.size === 0
        ? documentsPage.results
        : [
            ...pinnedDocuments,
            ...documentsPage.results.filter((document) => !pinnedIds.has(document._id)),
          ],
    [documentsPage.results, pinnedDocuments, pinnedIds],
  );

  useEffect(
    () =>
      client.subscribeToConnectionState((connection) => {
        const current = uploadNoticeRef.current;
        if (current === null || current.phase === "failed" || current.phase === "synced") return;
        if (
          connection.isWebSocketConnected &&
          connection.inflightMutations > 0 &&
          current.phase === "local"
        ) {
          writeUploadNotice({ ...current, phase: "syncing" });
          return;
        }
        if (
          connection.isWebSocketConnected &&
          connection.inflightMutations === 0 &&
          current.phase !== "queued" &&
          current.token !== undefined &&
          uploadVerifyRef.current !== current.token
        ) {
          const { fileName, token } = current;
          uploadVerifyRef.current = token;
          void client
            .query(api.remote.hostedUrl, { token })
            .then((url) => {
              if (typeof url !== "string" || uploadNoticeRef.current?.token !== token) return;
              writeUploadNotice({ fileName, phase: "synced", token });
            })
            .catch(() => {
              if (uploadVerifyRef.current === token) uploadVerifyRef.current = null;
            });
        }
      }),
    [writeUploadNotice],
  );

  const selectedQueryDocument = selectedDocumentRows?.[0] ?? null;
  const selectedDocument =
    selectedQueryDocument?._id === selectedDocumentId
      ? selectedQueryDocument
      : createdFallback?._id === selectedDocumentId
        ? createdFallback
        : null;
  // A document's revisions are read on the device while the panel is open, so it lists refused
  // writes and savepoints offline too, the ones only this device holds among them.
  const revisionsPage = useQuery(
    api.rev.list,
    selectedDocumentId === null || !historyOpen
      ? "skip"
      : { id: selectedDocumentId, paginationOpts: { cursor: null, numItems: 64 } },
  );
  const revisions = useMemo(() => revisionsPage?.page ?? [], [revisionsPage]);
  const sections = useMemo(() => revisionSections(revisions), [revisions]);
  const preview = revisions.find((revision) => revision.revId === selectedHistoryRevId) ?? null;

  useEffect(() => {
    if (createdFallback && documents.some((item) => item._id === createdFallback._id)) {
      setCreatedFallback(null);
    }
  }, [createdFallback, documents]);

  // A push rebases the local rows against the server's answer, and a read taken inside that
  // window omits rows that are about to come back. Re-selecting on such a snapshot moves the user
  // onto another document and discards the title they were typing, so an absence only counts as a
  // deletion once it outlives the window. The list holds only the pages loaded so far, so the
  // selected document's own read is what says it is gone.
  const selectedMissing =
    selectedDocumentRows !== undefined &&
    selectedDocumentRows.length === 0 &&
    createdFallback?._id !== selectedDocumentId;
  useEffect(() => {
    if (selectedDocumentId === null) {
      const first = documents[0]?._id;
      if (first !== undefined) setSelectedDocumentId(first);
      return;
    }
    if (!selectedMissing) return;
    const reselect = window.setTimeout(() => {
      setSelectedDocumentId((current) =>
        current === selectedDocumentId
          ? (documents.find((item) => item._id !== current)?._id ?? null)
          : current,
      );
    }, reselectGraceMs);
    return () => window.clearTimeout(reselect);
  }, [documents, selectedDocumentId, selectedMissing]);

  // One binding per document, kept across switches, so a document switched back to while its
  // saves drain is still edited through the binding that holds them. The seed is read only when
  // the binding is made; every later read arrives through the watch.
  const seedTitle = selectedDocument?.title ?? "";
  const title = useMemo(() => {
    if (selectedDocumentId === null) return null;
    const id = selectedDocumentId;
    const held = titlesRef.current.get(id);
    if (held !== undefined) return held;
    const created = new Title(
      (edit) => client.mutation(api.documents.editTitle, { id, ...edit }),
      seedTitle,
    );
    titlesRef.current.set(id, created);
    return created;
  }, [seedTitle, selectedDocumentId]);
  useEffect(() => {
    titleRef.current = title;
  }, [title]);
  // A read reaches the binding as the watch delivers it, never from a render's effect: an effect
  // runs later, and a read delivered while a save was pending, taken once the save resolved,
  // would undo the keystrokes the save authored.
  useEffect(() => {
    if (title === null || selectedDocumentId === null) return;
    const watch = client.watchQuery(api.documents.read, { id: selectedDocumentId });
    const read = (): void => {
      let row: DocumentSummary | undefined;
      try {
        row = watch.localQueryResult()?.[0];
      } catch {
        return;
      }
      if (row !== undefined) title.read(row.title);
    };
    const stop = watch.onUpdate(read);
    read();
    return stop;
  }, [selectedDocumentId, title]);

  useEffect(() => {
    setSelectedHistoryRevId(null);
  }, [selectedDocumentId]);

  // The device moves to an identity's own partition of the store once the deployment accepts it,
  // so the document selected under the last identity is selected again from the new list.
  const partition = `${sessionState.name ?? ""}:${String(sessionState.accepted)}`;
  const signedInAs = useRef(partition);
  useEffect(() => {
    if (signedInAs.current === partition) return;
    signedInAs.current = partition;
    titlesRef.current.clear();
    setCreatedFallback(null);
    setSelectedDocumentId(null);
  }, [partition]);

  const settleTitle = useCallback(async () => {
    await titleRef.current?.settled;
  }, []);

  const flushBodyCommits = useCallback(async () => await editorPaneRef.current?.flushCommits(), []);
  useEffect(() => {
    const flush = (): void => {
      void titleRef.current?.settled;
      void flushBodyCommits();
    };
    const onVisibility = (): void => {
      if (document.visibilityState === "hidden") flush();
    };
    window.addEventListener("blur", flush);
    window.addEventListener("beforeunload", flush);
    document.addEventListener("visibilitychange", onVisibility);
    return () => {
      window.removeEventListener("blur", flush);
      window.removeEventListener("beforeunload", flush);
      document.removeEventListener("visibilitychange", onVisibility);
    };
  }, [flushBodyCommits]);

  const createDocument = useCallback(async () => {
    if (documentsQuery !== "ready") return;
    setAppError(null);
    try {
      const created = await client.mutation(api.documents.write, {});
      setCreatedFallback(created);
      setSelectedDocumentId(created._id);
      setMobilePane("document");
      setSearchQuery("");
    } catch (error) {
      setAppError(errorMessage(error));
    }
  }, [documentsQuery]);
  const createDocumentFromEmpty = useCallback(() => void createDocument(), [createDocument]);
  const loadingDocumentEmpty = useMemo(
    () => <EmptyDocumentState query="loading" onCreate={createDocumentFromEmpty} />,
    [createDocumentFromEmpty],
  );

  const closeBody = useCallback(async () => await editorPaneRef.current?.close(), []);
  const deleteDocument = useCallback(async () => {
    if (!selectedDocument) return;
    setDeleteBusy(true);
    setAppError(null);
    const selectedIndex = documents.findIndex((item) => item._id === selectedDocument._id);
    const nextDocument = documents[selectedIndex + 1] ?? documents[selectedIndex - 1] ?? null;
    try {
      await settleTitle();
      await closeBody();
      await client.mutation(api.documents.del, { id: selectedDocument._id });
      setSelectedDocumentId(nextDocument?._id ?? null);
      setMobilePane(nextDocument ? "document" : "documents");
      if (createdFallback?._id === selectedDocument._id) setCreatedFallback(null);
      setHistoryOpen(false);
      setDeleteOpen(false);
    } catch (error) {
      setAppError(errorMessage(error));
    } finally {
      setDeleteBusy(false);
    }
  }, [closeBody, createdFallback, documents, selectedDocument, settleTitle]);

  const flushBody = useCallback(async () => await editorPaneRef.current?.flush(), []);
  const focusBody = useCallback(() => editorPaneRef.current?.focus(), []);
  const selectFile = useCallback(() => editorPaneRef.current?.selectFile(), []);
  const showDocuments = useCallback(() => setMobilePane("documents"), []);
  const openDelete = useCallback(() => setDeleteOpen(true), []);
  const openHistory = useCallback(() => setHistoryOpen(true), []);
  const createSnapshot = useCallback(async () => {
    if (!selectedDocument || snapshotPendingRef.current) return;
    snapshotPendingRef.current = true;
    setHistoryBusy(true);
    setAppError(null);
    try {
      await flushBody();
      await settleTitle();
      const revision = await client.mutation(api.rev.create, { id: selectedDocument._id });
      setSelectedHistoryRevId(revision.revId);
    } catch (error) {
      setAppError(errorMessage(error));
    } finally {
      snapshotPendingRef.current = false;
      setHistoryBusy(false);
    }
  }, [flushBody, selectedDocument, settleTitle]);

  const restoreRevision = useCallback(async () => {
    if (!selectedDocument || !preview || preview.status === "active") return;
    setHistoryBusy(true);
    setAppError(null);
    try {
      await flushBody();
      await settleTitle();
      await client.mutation(api.rev.restore, {
        id: selectedDocument._id,
        revId: preview.revId,
      });
      setBodyReopenNonce((nonce) => nonce + 1);
      setSelectedHistoryRevId(null);
    } catch (error) {
      setAppError(errorMessage(error));
    } finally {
      setHistoryBusy(false);
    }
  }, [flushBody, preview, selectedDocument, settleTitle]);

  const filteredDocuments = searching ? searchPage.results : documents;
  const documentListRef = useRef<HTMLDivElement | null>(null);
  const loadMoreRef = useRef<HTMLDivElement | null>(null);
  useLoadMore(documentListRef, loadMoreRef, listedPage.loadMore, listedPage.status);
  const uploadBusy = uploadNotice?.phase === "queued";

  return (
    <div className="demoShell">
      <main className="demoMain">
        <div className="documentsLayout" data-mobile-pane={mobilePane}>
          <aside className="panel documentsSidebar">
            <SearchToolbar
              createDisabled={documentsQuery !== "ready" || uploadBusy}
              pinned={pinnedIds.size}
              query={searchQuery}
              onCreate={createDocumentFromEmpty}
              onQuery={setSearchQuery}
            />

            <div ref={documentListRef} className="documentList">
              {documentsQuery === "loading" ? (
                <div className="documentListEmpty">Loading documents</div>
              ) : (
                filteredDocuments.map((document) => (
                  <DocumentRow
                    key={document._id}
                    active={document._id === selectedDocumentId}
                    document={document}
                    pinned={pinnedIds.has(document._id)}
                    onSelect={selectDocument}
                    onTogglePin={togglePin}
                  />
                ))
              )}
              {documentsQuery === "ready" && filteredDocuments.length === 0 ? (
                <div className="documentListEmpty">
                  {searchQuery ? "No matching documents." : "No documents yet."}
                </div>
              ) : null}
              {listedPage.status === "LoadingMore" ? (
                <div className="documentListMore">
                  <Loader2 className="animate-spin" size={14} />
                  Loading more
                </div>
              ) : null}
              <div ref={loadMoreRef} className="documentListEnd" aria-hidden="true" />
            </div>

            {appError ? (
              <div className="sidebarError" role="alert">
                {appError}
              </div>
            ) : null}
          </aside>

          <section ref={documentPanelRef} className="panel documentPanel">
            <PanelHeader
              body={bodyStatus}
              selected={selectedDocument !== null}
              title={title}
              titleDisabled={selectedDocumentId === null}
              upload={uploadNotice?.phase}
              onAttach={selectFile}
              onBack={showDocuments}
              onDelete={openDelete}
              onEnter={focusBody}
              onError={reportCaught}
              onHistory={openHistory}
            />

            {selectedDocumentId === null ? null : (
              <DocumentMeta
                key={selectedDocumentId}
                documentId={selectedDocumentId}
                signedIn={sessionState.accepted}
                reportError={reportCaught}
              />
            )}

            {uploadNotice ? <UploadStatus notice={uploadNotice} /> : null}

            <div className="documentViewport">
              {selectedDocumentId === null ? (
                <EmptyDocumentState query={documentsQuery} onCreate={createDocumentFromEmpty} />
              ) : (
                <Suspense fallback={loadingDocumentEmpty}>
                  <EditorPane
                    ref={editorPaneRef}
                    key={selectedDocumentId}
                    documentId={selectedDocumentId}
                    empty={loadingDocumentEmpty}
                    onStatusChange={setBodyStatus}
                    panelRef={documentPanelRef}
                    reopenNonce={bodyReopenNonce}
                    reportError={reportError}
                    resolveFileUrl={resolveFileUrl}
                    uploadFile={uploadFile}
                  />
                </Suspense>
              )}
            </div>
          </section>
        </div>

        {historyOpen && selectedDocument ? (
          <RevisionsPanel
            busy={historyBusy}
            document={selectedDocument}
            error={appError}
            preview={preview}
            sections={sections}
            onClose={() => setHistoryOpen(false)}
            onCreateSavepoint={() => void createSnapshot()}
            onRestore={() => void restoreRevision()}
            onSelect={setSelectedHistoryRevId}
          />
        ) : null}
        {deleteOpen && selectedDocument ? (
          <DeleteDialog
            busy={deleteBusy}
            title={selectedDocument.title || "Untitled"}
            onCancel={() => setDeleteOpen(false)}
            onConfirm={() => void deleteDocument()}
          />
        ) : null}
      </main>
    </div>
  );
}

/**
 * Loads the next page whenever `sentinel`, the list's last element, scrolls within reach of
 * `root`'s viewport, and again after each page lands while it still is: a page shorter than the
 * viewport never scrolls it out.
 */
function useLoadMore(
  root: RefObject<HTMLElement | null>,
  sentinel: RefObject<HTMLElement | null>,
  loadMore: (numItems: number) => void,
  status: PaginationStatus,
): void {
  const visible = useRef(false);
  useEffect(() => {
    const target = sentinel.current;
    if (target === null) return;
    const observer = new IntersectionObserver(
      ([entry]) => {
        visible.current = entry?.isIntersecting ?? false;
        if (visible.current) loadMore(pageSize);
      },
      { root: root.current, rootMargin: "0px 0px 320px 0px" },
    );
    observer.observe(target);
    return () => observer.disconnect();
  }, [loadMore, root, sentinel]);
  useEffect(() => {
    if (status === "CanLoadMore" && visible.current) loadMore(pageSize);
  }, [loadMore, status]);
}

function UploadStatus(props: { notice: UploadNotice }): ReactElement {
  const { notice } = props;
  const connection = useConvexConnectionState();
  const offline = !connection.isWebSocketConnected;
  const label =
    notice.phase === "queued"
      ? "Saving locally"
      : notice.phase === "local"
        ? offline
          ? "Saved offline · queued"
          : "Saved locally · queued"
        : notice.phase === "syncing"
          ? "Uploading to Convex"
          : notice.phase === "synced"
            ? "Available everywhere"
            : "Upload failed";
  return (
    <div className={`uploadStatus uploadStatus--${notice.phase}`} role="status">
      {notice.phase === "queued" || notice.phase === "syncing" ? (
        <Loader2 className="animate-spin" size={15} />
      ) : notice.phase === "failed" ? (
        <TriangleAlert size={15} />
      ) : (
        <CircleCheck size={15} />
      )}
      <span>
        <strong>{label}</strong>
        <small>{notice.fileName}</small>
      </span>
    </div>
  );
}

/** Where the device's link to the deployment stands, as Convex's `ConnectionState` tells it. */
type Link = "online" | "offline" | "starting";

function RemoteStatus(props: { body: EditorStatus | null }): ReactElement {
  const { body } = props;
  const connection = useConvexConnectionState();
  const link: Link = connection.isWebSocketConnected
    ? "online"
    : connection.hasEverConnected || connection.connectionRetries > 0
      ? "offline"
      : "starting";
  const failure = body?.error?.message;
  const label = failure
    ? "Save failed"
    : body?.queued
      ? "Saving locally"
      : // A write the deployment has not settled is still syncing, whether or not the body has
        // seen its rows come back.
        body?.draft || connection.inflightMutations > 0
        ? link === "offline"
          ? "Saved locally · queued"
          : "Saved locally · syncing"
        : link === "online"
          ? "Synced"
          : link === "offline"
            ? "Offline"
            : "Connecting";
  const icon = failure ? (
    <TriangleAlert size={15} />
  ) : body?.queued ? (
    <Loader2 className="animate-spin" size={15} />
  ) : body?.draft ? (
    <CloudUpload size={15} strokeWidth={2} />
  ) : link === "online" ? (
    <Cloud size={15} strokeWidth={2} />
  ) : link === "starting" ? (
    <Loader2 className="animate-spin" size={15} />
  ) : (
    <CloudOff size={15} strokeWidth={2} />
  );
  return (
    <span
      className={`syncStatus syncStatus--${failure ? "error" : link}`}
      title={failure ?? label}
      aria-label={failure ? `${label}: ${failure}` : label}
      role="status"
    >
      <span className="syncStatusIcon" aria-hidden="true">
        {icon}
      </span>
      <span className="syncStatusLabel">{label}</span>
    </span>
  );
}

/** The list's search, the create button, and the device's pins: renders only as they change. */
const SearchToolbar = memo(function SearchToolbar(props: {
  createDisabled: boolean;
  pinned: number;
  query: string;
  onCreate: () => void;
  onQuery: (query: string) => void;
}): ReactElement {
  const { onQuery } = props;
  return (
    <div className="searchToolbar">
      <SignInBar session={session} />
      <div className="searchRow">
        <div className="searchField">
          <Search className="shrink-0" size={15} />
          <input
            aria-label="Search documents"
            className="mobileSearchInput min-w-0 flex-1 border-0 bg-transparent p-0 text-sm text-content-primary placeholder:text-content-tertiary focus:ring-0"
            value={props.query}
            onChange={(event) => onQuery(event.target.value)}
            placeholder="Search documents"
            type="text"
          />
          {props.query ? (
            <button
              className="searchClear"
              type="button"
              aria-label="Clear search"
              onClick={() => onQuery("")}
            >
              <X size={14} />
            </button>
          ) : null}
        </div>
        <button
          className="createButton"
          type="button"
          aria-label="Create document"
          title="New document"
          disabled={props.createDisabled}
          onClick={props.onCreate}
        >
          <Plus size={16} />
        </button>
      </div>
      {props.pinned > 0 ? (
        <div className="pinnedCount">
          <Pin className="shrink-0" size={12} />
          {props.pinned} pinned on this device
        </div>
      ) : null}
    </div>
  );
});

/**
 * The open document's title and actions. It takes no row of the document, so a keystroke that
 * changes the row renders the title input alone.
 */
const PanelHeader = memo(function PanelHeader(props: {
  body: EditorStatus | null;
  selected: boolean;
  title: Title | null;
  titleDisabled: boolean;
  upload: UploadNotice["phase"] | undefined;
  onAttach: () => void;
  onBack: () => void;
  onDelete: () => void;
  onEnter: () => void;
  onError: (error: unknown) => void;
  onHistory: () => void;
}): ReactElement {
  const busy = props.upload === "queued";
  return (
    <header className="panelHeader">
      <button
        className="iconButton mobileBack"
        type="button"
        aria-label="Back to documents"
        disabled={busy}
        onClick={props.onBack}
      >
        <ArrowLeft size={18} />
      </button>
      <div className="documentPanelTitle">
        <FileText className="shrink-0" size={15} />
        <div>
          <TitleInput
            // A local query re-read reports `loading` for a frame, so the selected row is absent
            // while it is unchanged. Disabling on that blurs the focused input and the browser
            // drops every keystroke until it is re-enabled.
            disabled={props.titleDisabled}
            title={props.title}
            onEnter={props.onEnter}
            onError={props.onError}
          />
        </div>
      </div>
      <div className="flex items-center gap-1">
        <RemoteStatus body={props.body} />
        <button
          className="iconButton"
          type="button"
          aria-label="Attach a file"
          disabled={!props.selected || busy}
          onClick={props.onAttach}
          title="Attach a file offline"
        >
          {busy ? <Loader2 className="animate-spin" size={16} /> : <Paperclip size={16} />}
        </button>
        <button
          className="iconButton"
          type="button"
          aria-label="Open revisions"
          disabled={!props.selected}
          onClick={props.onHistory}
          title="Revisions"
        >
          <History size={16} />
        </button>
        <button
          className="iconButton danger"
          type="button"
          aria-label="Delete document"
          disabled={!props.selected}
          onClick={props.onDelete}
          title="Delete document"
        >
          <Trash2 size={15} />
        </button>
      </div>
    </header>
  );
});

/**
 * The selected document's title as its binding drafts it: a keystroke renders this input alone,
 * not the page around it.
 */
const TitleInput = memo(function TitleInput(props: {
  disabled: boolean;
  title: Title | null;
  onEnter: () => void;
  onError: (error: unknown) => void;
}): ReactElement {
  const { title, onError } = props;
  const subscribe = useCallback(
    (notify: () => void) => title?.subscribe(notify) ?? noSubscription,
    [title],
  );
  const read = useCallback(() => title?.draft ?? "", [title]);
  const draft = useSyncExternalStore(subscribe, read, read);
  return (
    <input
      className="documentTitleInput"
      aria-label="Document title"
      disabled={props.disabled}
      placeholder="Untitled"
      title={draft}
      value={draft}
      onChange={(event) => {
        void title?.type(event.currentTarget.value).catch(onError);
      }}
      onKeyDown={(event) => {
        if (event.key === "Escape") {
          event.currentTarget.blur();
          return;
        }
        if (event.key !== "Enter") return;
        event.preventDefault();
        props.onEnter();
      }}
    />
  );
});

function DeleteDialog(props: {
  busy: boolean;
  onCancel: () => void;
  onConfirm: () => void;
  title: string;
}): ReactElement {
  const cancelRef = useRef<HTMLButtonElement | null>(null);

  useEffect(() => {
    cancelRef.current?.focus();
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !props.busy) props.onCancel();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [props.busy, props.onCancel]);

  return (
    <div
      className="dialogBackdrop"
      role="presentation"
      onMouseDown={props.busy ? undefined : props.onCancel}
    >
      <div
        aria-describedby="delete-document-description"
        aria-labelledby="delete-document-title"
        aria-modal="true"
        className="deleteDialog"
        role="alertdialog"
        onMouseDown={(event) => event.stopPropagation()}
      >
        <div className="deleteDialogIcon">
          <Trash2 size={18} />
        </div>
        <div>
          <h2 id="delete-document-title">Delete this document?</h2>
          <p id="delete-document-description">
            “{props.title}” will be permanently removed from this workspace.
          </p>
        </div>
        <div className="deleteDialogActions">
          <button
            ref={cancelRef}
            className="textButton"
            type="button"
            disabled={props.busy}
            onClick={props.onCancel}
          >
            Cancel
          </button>
          <button
            className="dangerButton"
            type="button"
            disabled={props.busy}
            onClick={props.onConfirm}
          >
            {props.busy ? <Loader2 className="animate-spin" size={14} /> : <Trash2 size={14} />}
            {props.busy ? "Deleting" : "Delete document"}
          </button>
        </div>
      </div>
    </div>
  );
}

/** Whether the list's first page has landed. */
type ListQuery = "loading" | "ready";

function EmptyDocumentState(props: { query: ListQuery; onCreate: () => void }): ReactElement {
  const loading = props.query === "loading";
  return (
    <div className="emptyDocumentState">
      <div>
        <FileText size={18} />
        <h1>{loading ? "Loading documents" : "No document selected"}</h1>
        <p>
          {loading ? "Checking the local store." : "Create a document to start writing locally."}
        </p>
        {props.query === "ready" ? (
          <button className="primaryCommand" type="button" onClick={props.onCreate}>
            <Plus size={15} />
            New document
          </button>
        ) : null}
      </div>
    </div>
  );
}

function embeddedFileToken(url: string): string | null {
  const path = (() => {
    try {
      return new URL(url, globalThis.location?.origin).pathname;
    } catch {
      return url;
    }
  })();
  if (!path.startsWith(embeddedFilePath)) return null;
  try {
    return decodeURIComponent(path.slice(embeddedFilePath.length));
  } catch {
    return null;
  }
}

function isLocalFileUrl(url: string): boolean {
  return url.startsWith("blob:") || url.startsWith("data:");
}

function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}
