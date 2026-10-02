import {
  Fragment,
  lazy,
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
  Clock3,
  Cloud,
  CloudOff,
  CloudUpload,
  FileText,
  History,
  Loader2,
  Paperclip,
  Pin,
  Plus,
  RotateCcw,
  Save,
  Search,
  Trash2,
  TriangleAlert,
  X,
} from "lucide-react";

import {
  UploadFetch,
  type EmbeddedConnectionState,
  type EmbeddedRevision,
} from "@estifanos-sh/convex-embedded/browser";

import { api } from "~convex/_generated/api";
import type { DocumentSummary } from "~convex/documents";
import type { Id } from "~convex/_generated/dataModel";
import { pinned as pinnedDocumentsQuery, toggle as togglePinMutation } from "~local/pins";
import type { EditorPaneHandle } from "./editor-pane";
import { DocumentRow } from "./document-row";
import type { EditorStatus } from "./lib/body";
import { client } from "./lib/client";
import { Title } from "../../../app/lib/title";
import { Pages, type PagesSnapshot, type PagesStatus } from "../../../app/lib/pages";

const embeddedFilePath = "/__convex_embedded/file/";
const upload = new UploadFetch(client);
const timeFormatter = new Intl.DateTimeFormat(undefined, {
  day: "numeric",
  hour: "numeric",
  minute: "2-digit",
  month: "short",
});

type EmbeddedRev = {
  revId: string;
  rootId: string;
  origin: "edit" | "peer" | "reroot" | "set" | "savepoint";
  status: "current" | "archived" | "conflict";
  updatedTime: number;
};

type HistoryPreview = {
  createdAt: number;
  merge: EmbeddedRevision["merge"];
  rev: EmbeddedRev;
  updatedAt: number;
};

type HistoryGroup = {
  count: number;
  latestTime: number;
  earliestTime: number;
  kind: "activity" | "snapshot" | "restore" | "conflict";
  rev: EmbeddedRev;
};

type UploadNotice = {
  fileName: string;
  phase: "queued" | "local" | "syncing" | "synced" | "failed";
  token?: string;
};

const reselectGraceMs = 1_500;
/** Rows per page of the list; the deployment serves at most 64 documents a page. */
const pageSize = 32;
const documentKey = (document: DocumentSummary): string => document._id;
const EditorPane = lazy(async () => await import("./editor-pane"));

export function App(): ReactElement {
  const [selectedDocumentId, setSelectedDocumentId] = useState<Id<"documents"> | null>(null);
  const selectedDocumentIdRef = useRef(selectedDocumentId);
  selectedDocumentIdRef.current = selectedDocumentId;
  const [appError, setAppError] = useState<string | null>(null);
  const reportError = useCallback((message: string) => setAppError(message), []);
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
        const uploadUrl = await client.mutation(api.files.generateUploadUrl, {});
        const response = await upload.fetch(uploadUrl, {
          body: file,
          headers: { "content-type": file.type || "application/octet-stream" },
          method: "POST",
        });
        if (!response.ok) throw new Error(await uploadResponseError(response));
        const { storageId } = (await response.json()) as { storageId: string };
        if (selectedDocumentIdRef.current !== documentId) {
          throw new Error("The active document changed before the file was attached.");
        }
        const token = crypto.randomUUID();
        await client.mutation(api.files.attach, {
          contentType: file.type || "application/octet-stream",
          documentId,
          name: file.name,
          size: file.size,
          storageId: storageId as Id<"_storage">,
          token,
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
  const connection = useConnectionState();
  const [searchQuery, setSearchQuery] = useState("");
  const documentPages = useMemo(
    () =>
      new Pages<DocumentSummary>(
        (paginationOpts) => client.watch(api.documents.list, { paginationOpts }),
        pageSize,
        documentKey,
      ),
    [],
  );
  const documentsPage = usePages(documentPages);
  const searchText = searchQuery.trim();
  const searchPages = useMemo(
    () =>
      searchText === ""
        ? null
        : new Pages<DocumentSummary>(
            (paginationOpts) =>
              client.watch(api.documents.search, { query: searchText, paginationOpts }),
            pageSize,
            documentKey,
          ),
    [searchText],
  );
  const searchPage = usePages(searchPages ?? documentPages);
  const documentsQuery: QueryState<unknown>["query"] =
    documentsPage.error !== undefined
      ? "failed"
      : documentsPage.status === "LoadingFirstPage"
        ? "loading"
        : "ready";
  const selectedDocumentWatch = useMemo(
    () =>
      selectedDocumentId === null
        ? null
        : client.watch(api.documents.read, { id: selectedDocumentId }),
    [selectedDocumentId],
  );
  const selectedDocumentQuery = useEmbeddedWatch(selectedDocumentWatch);
  const pinnedWatch = useMemo(() => client.watch(pinnedDocumentsQuery, {}), []);
  const pinnedQuery = useEmbeddedWatch(pinnedWatch);
  const pinnedDocuments = useMemo(
    () => (pinnedQuery.query === "ready" ? pinnedQuery.value : []),
    [pinnedQuery],
  );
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
  const bootError =
    connection.local.status === "failed" ? connection.local.error.message : undefined;
  const olderStore =
    connection.local.status === "failed" &&
    connection.local.error.code === "EMBEDDED_STORE_INCOMPATIBLE";
  const documentsError =
    documentsPage.error !== undefined
      ? documentsPage.error
      : selectedDocumentQuery.query === "failed"
        ? selectedDocumentQuery.error
        : undefined;
  const [createdFallback, setCreatedFallback] = useState<DocumentSummary | null>(null);
  const [historyOpen, setHistoryOpen] = useState(false);
  const [deleteOpen, setDeleteOpen] = useState(false);
  const [deleteBusy, setDeleteBusy] = useState(false);
  const [revs, setRevs] = useState<EmbeddedRev[]>([]);
  const [preview, setPreview] = useState<HistoryPreview | null>(null);
  const [selectedHistoryRevId, setSelectedHistoryRevId] = useState<string | null>(null);
  const [historyBusy, setHistoryBusy] = useState(false);
  const titlesRef = useRef(new Map<Id<"documents">, Title>());
  const titleRef = useRef<Title | null>(null);
  const previewCacheRef = useRef(new Map<string, HistoryPreview>());
  const selectedHistoryRevIdRef = useRef<string | null>(null);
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
      client.connection.subscribe((connection) => {
        const current = uploadNoticeRef.current;
        if (current === null || current.phase === "failed" || current.phase === "synced") return;
        if (
          connection.replication.status === "online" &&
          connection.replication.sync === "queued" &&
          current.phase === "local"
        ) {
          writeUploadNotice({ ...current, phase: "syncing" });
          return;
        }
        if (
          connection.replication.status === "online" &&
          connection.replication.sync === "idle" &&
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

  const selectedQueryDocument =
    selectedDocumentQuery.query === "ready" ? (selectedDocumentQuery.value[0] ?? null) : null;
  const selectedDocument =
    selectedQueryDocument?._id === selectedDocumentId
      ? selectedQueryDocument
      : createdFallback?._id === selectedDocumentId
        ? createdFallback
        : null;
  const currentTitle = selectedDocument ? selectedDocument.title : "No document selected";
  const currentRev = useMemo(() => currentRevFromList(revs), [revs]);
  const historyGroups = useMemo(() => groupSavedRevs(revs), [revs]);
  const historyConnected = connection.replication.status === "online";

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
    selectedDocumentQuery.query === "ready" &&
    selectedDocumentQuery.value.length === 0 &&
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
  const subscribeTitle = useCallback(
    (notify: () => void) => title?.subscribe(notify) ?? noSubscription,
    [title],
  );
  const readTitleDraft = useCallback(() => title?.draft ?? "", [title]);
  const titleDraft = useSyncExternalStore(subscribeTitle, readTitleDraft, readTitleDraft);

  // A read reaches the binding as the watch delivers it, never from a render's effect: an effect
  // runs later, and a read delivered while a save was pending, taken once the save resolved,
  // would undo the keystrokes the save authored.
  useEffect(() => {
    if (title === null || selectedDocumentWatch === null) return;
    const read = (): void => {
      let row: DocumentSummary | undefined;
      try {
        row = selectedDocumentWatch.localQueryResult()?.[0];
      } catch {
        return;
      }
      if (row !== undefined) title.read(row.title);
    };
    read();
    return selectedDocumentWatch.onUpdate(read);
  }, [selectedDocumentWatch, title]);

  useEffect(() => {
    if (!selectedDocument) return;
    setPreview(null);
    setSelectedHistoryRevId(null);
    selectedHistoryRevIdRef.current = null;
    previewCacheRef.current.clear();
    setRevs([]);
  }, [selectedDocument?._id]);

  const refreshHistory = useCallback(async () => {
    if (!selectedDocument) return;
    const result = await client.query(api.rev.list, {
      where: { id: selectedDocument._id },
      paginationOpts: { cursor: null, numItems: 64 },
    });
    setRevs(sortRevs(result.page.map(revisionFromWire)));
  }, [selectedDocument]);

  useEffect(() => {
    if (!selectedDocument || !historyOpen || !historyConnected) return;
    void refreshHistory().catch((error) => setAppError(errorMessage(error)));
  }, [historyConnected, historyOpen, refreshHistory, selectedDocument]);

  useEffect(() => {
    if (!selectedDocument || !historyOpen || !historyConnected) return;
    const watch = client.watch(api.rev.list, {
      where: { id: selectedDocument._id },
      paginationOpts: { cursor: null, numItems: 64 },
    });
    const read = () => {
      try {
        const result = watch.localQueryResult();
        if (result) setRevs(sortRevs(result.page.map(revisionFromWire)));
      } catch (error) {
        setAppError(errorMessage(error));
      }
    };
    const unsubscribe = watch.onUpdate(read);
    read();
    return unsubscribe;
  }, [historyConnected, historyOpen, selectedDocument]);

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
  const createSnapshot = useCallback(async () => {
    if (!selectedDocument || snapshotPendingRef.current) return;
    snapshotPendingRef.current = true;
    setHistoryBusy(true);
    setAppError(null);
    try {
      await flushBody();
      await settleTitle();
      const revision = await client.mutation(api.rev.create, {
        id: selectedDocument._id,
      });
      const nextPreview = previewFromRevision(revision);
      previewCacheRef.current.set(nextPreview.rev.revId, nextPreview);
      selectedHistoryRevIdRef.current = nextPreview.rev.revId;
      setSelectedHistoryRevId(nextPreview.rev.revId);
      setPreview(nextPreview);
      await refreshHistory();
    } catch (error) {
      setAppError(errorMessage(error));
    } finally {
      snapshotPendingRef.current = false;
      setHistoryBusy(false);
    }
  }, [flushBody, refreshHistory, selectedDocument, settleTitle]);

  const selectRev = useCallback(
    async (rev: EmbeddedRev) => {
      if (!selectedDocument) return;
      selectedHistoryRevIdRef.current = rev.revId;
      setSelectedHistoryRevId(rev.revId);
      setAppError(null);
      const cached = previewCacheRef.current.get(rev.revId);
      if (cached) {
        setPreview(cached);
        return;
      }
      setPreview(null);
      setHistoryBusy(true);
      try {
        const revision = await client.query(api.rev.get, {
          id: selectedDocument._id,
          revId: rev.revId,
        });
        if (selectedHistoryRevIdRef.current !== rev.revId) return;
        if (!revision) {
          setPreview(null);
          setAppError(`Snapshot from ${formatTime(rev.updatedTime)} could not be loaded.`);
          return;
        }
        const nextPreview = previewFromRevision(revision, rev);
        previewCacheRef.current.set(rev.revId, nextPreview);
        setPreview(nextPreview);
      } catch (error) {
        if (selectedHistoryRevIdRef.current === rev.revId) setAppError(errorMessage(error));
      } finally {
        setHistoryBusy(false);
      }
    },
    [selectedDocument],
  );

  const restorePreview = useCallback(async () => {
    if (!selectedDocument || !preview || preview.rev.status === "current") return;
    setHistoryBusy(true);
    setAppError(null);
    try {
      await flushBody();
      await settleTitle();
      await client.mutation(api.rev.restore, {
        id: selectedDocument._id,
        revId: preview.rev.revId,
      });
      setBodyReopenNonce((nonce) => nonce + 1);
      previewCacheRef.current.clear();
      await refreshHistory();
      setPreview(null);
      setSelectedHistoryRevId(null);
      selectedHistoryRevIdRef.current = null;
    } catch (error) {
      setAppError(errorMessage(error));
    } finally {
      setHistoryBusy(false);
    }
  }, [flushBody, preview, refreshHistory, selectedDocument, settleTitle]);

  const filteredDocuments = searchPages === null ? documents : searchPage.results;
  const documentListRef = useRef<HTMLDivElement | null>(null);
  const loadMoreRef = useRef<HTMLDivElement | null>(null);
  useLoadMore(
    documentListRef,
    loadMoreRef,
    (searchPages ?? documentPages).loadMore,
    searchPages === null ? documentsPage.status : searchPage.status,
  );
  const uploadBusy = uploadNotice?.phase === "queued";

  return (
    <div className="demoShell">
      <main className="demoMain">
        <div className="documentsLayout" data-mobile-pane={mobilePane}>
          <aside className="panel documentsSidebar">
            <div className="searchToolbar">
              <div className="searchRow">
                <div className="searchField">
                  <Search className="shrink-0" size={15} />
                  <input
                    aria-label="Search documents"
                    className="mobileSearchInput min-w-0 flex-1 border-0 bg-transparent p-0 text-sm text-content-primary placeholder:text-content-tertiary focus:ring-0"
                    value={searchQuery}
                    onChange={(event) => setSearchQuery(event.target.value)}
                    placeholder="Search documents"
                    type="text"
                  />
                  {searchQuery ? (
                    <button
                      className="searchClear"
                      type="button"
                      aria-label="Clear search"
                      onClick={() => setSearchQuery("")}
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
                  disabled={documentsQuery !== "ready" || uploadBusy}
                  onClick={() => void createDocument()}
                >
                  <Plus size={16} />
                </button>
              </div>
              {pinnedIds.size > 0 ? (
                <div className="pinnedCount">
                  <Pin className="shrink-0" size={12} />
                  {pinnedIds.size} pinned on this device
                </div>
              ) : null}
            </div>

            <div ref={documentListRef} className="documentList">
              {olderStore ? (
                <OlderStoreNotice />
              ) : bootError ? (
                <div className="documentListEmpty">Documents unavailable — {bootError}</div>
              ) : documentsQuery === "loading" ? (
                <div className="documentListEmpty">Loading documents</div>
              ) : documentsQuery === "failed" ? (
                <div className="documentListEmpty">Documents unavailable</div>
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
              {documentsPage.status === "LoadingMore" ? (
                <div className="documentListMore">
                  <Loader2 className="animate-spin" size={14} />
                  Loading more
                </div>
              ) : null}
              <div ref={loadMoreRef} className="documentListEnd" aria-hidden="true" />
            </div>

            {appError || documentsError ? (
              <div className="sidebarError" role="alert">
                {appError ?? errorMessage(documentsError)}
              </div>
            ) : null}
          </aside>

          <section ref={documentPanelRef} className="panel documentPanel">
            <header className="panelHeader">
              <button
                className="iconButton mobileBack"
                type="button"
                aria-label="Back to documents"
                disabled={uploadBusy}
                onClick={() => setMobilePane("documents")}
              >
                <ArrowLeft size={18} />
              </button>
              <div className="documentPanelTitle">
                <FileText className="shrink-0" size={15} />
                <div>
                  <input
                    className="documentTitleInput"
                    aria-label="Document title"
                    // A local query re-read reports `loading` for a frame, so `selectedDocument`
                    // is null while the row is unchanged. Disabling on that blurs the focused
                    // input and the browser drops every keystroke until it is re-enabled.
                    disabled={selectedDocumentId === null}
                    placeholder="Untitled"
                    title={currentTitle}
                    value={titleDraft}
                    onChange={(event) => {
                      void title
                        ?.type(event.currentTarget.value)
                        .catch((error: unknown) => setAppError(errorMessage(error)));
                    }}
                    onKeyDown={(event) => {
                      if (event.key === "Escape") {
                        event.currentTarget.blur();
                        return;
                      }
                      if (event.key !== "Enter") return;
                      event.preventDefault();
                      editorPaneRef.current?.focus();
                    }}
                  />
                </div>
              </div>
              <div className="flex items-center gap-1">
                <RemoteStatus body={bodyStatus} connection={connection} />
                <button
                  className="iconButton"
                  type="button"
                  aria-label="Attach a file"
                  disabled={!selectedDocument || uploadBusy}
                  onClick={() => editorPaneRef.current?.selectFile()}
                  title="Attach a file offline"
                >
                  {uploadNotice?.phase === "queued" ? (
                    <Loader2 className="animate-spin" size={16} />
                  ) : (
                    <Paperclip size={16} />
                  )}
                </button>
                <button
                  className="iconButton"
                  type="button"
                  aria-label="Open snapshot history"
                  disabled={!selectedDocument}
                  onClick={() => {
                    if (selectedDocument) setHistoryOpen(true);
                  }}
                  title="Snapshot history"
                >
                  <History size={16} />
                  {historyGroups.length > 0 ? (
                    <span className="historyBadge">{historyGroups.length}</span>
                  ) : null}
                </button>
                <button
                  className="iconButton danger"
                  type="button"
                  aria-label="Delete document"
                  disabled={!selectedDocument}
                  onClick={() => setDeleteOpen(true)}
                  title="Delete document"
                >
                  <Trash2 size={15} />
                </button>
              </div>
            </header>

            {uploadNotice ? <UploadStatus notice={uploadNotice} connection={connection} /> : null}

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

        {historyOpen ? (
          <HistoryModal
            busy={historyBusy}
            currentRev={currentRev}
            currentTitle={currentTitle}
            document={selectedDocument}
            error={
              historyConnected ? appError : "Snapshot history becomes available when connected."
            }
            preview={preview}
            groups={historyGroups}
            selectedRevId={selectedHistoryRevId}
            onClose={() => setHistoryOpen(false)}
            onRefresh={() => {
              if (historyConnected) void refreshHistory();
            }}
            onRestore={() => void restorePreview()}
            onCreateSnapshot={() => void createSnapshot()}
            onSelect={(rev) => void selectRev(rev)}
            onSelectCurrent={() => {
              selectedHistoryRevIdRef.current = null;
              setSelectedHistoryRevId(null);
              setPreview(null);
              setAppError(null);
            }}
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

type QueryState<T> =
  | { query: "loading" }
  | { query: "ready"; value: T }
  | { query: "failed"; error: unknown };

type QueryWatch<T> = {
  localQueryResult(): T | undefined;
  onUpdate(callback: () => void): () => void;
};

const loadingQuery: QueryState<never> = { query: "loading" };
const noSubscription = () => {};

export function useEmbeddedWatch<T>(watch: QueryWatch<T> | null): QueryState<T> {
  const snapshot = useRef<{ state: QueryState<T>; watch: QueryWatch<T> | null }>({
    state: loadingQuery,
    watch,
  });
  const getSnapshot = useCallback((): QueryState<T> => {
    if (snapshot.current.watch !== watch) {
      snapshot.current = { state: loadingQuery, watch };
    }
    if (watch === null) return snapshot.current.state;
    try {
      const value = watch.localQueryResult();
      if (value === undefined) return snapshot.current.state;
      if (
        snapshot.current.state.query === "ready" &&
        Object.is(snapshot.current.state.value, value)
      ) {
        return snapshot.current.state;
      }
      return (snapshot.current.state = { query: "ready", value });
    } catch (error) {
      if (
        snapshot.current.state.query === "failed" &&
        Object.is(snapshot.current.state.error, error)
      ) {
        return snapshot.current.state;
      }
      return (snapshot.current.state = { query: "failed", error });
    }
  }, [watch]);
  const subscribe = useCallback(
    (notify: () => void) => watch?.onUpdate(notify) ?? noSubscription,
    [watch],
  );
  return useSyncExternalStore(subscribe, getSnapshot, getSnapshot);
}

function usePages<Item>(pages: Pages<Item>): PagesSnapshot<Item> {
  const read = useCallback(() => pages.snapshot, [pages]);
  return useSyncExternalStore(pages.subscribe, read, read);
}

/**
 * Loads the next page whenever `sentinel`, the list's last element, scrolls within reach of
 * `root`'s viewport, and again after each page lands while it still is: a page shorter than the
 * viewport never scrolls it out.
 */
function useLoadMore(
  root: RefObject<HTMLElement | null>,
  sentinel: RefObject<HTMLElement | null>,
  loadMore: () => boolean,
  status: PagesStatus,
): void {
  const visible = useRef(false);
  useEffect(() => {
    const target = sentinel.current;
    if (target === null) return;
    const observer = new IntersectionObserver(
      ([entry]) => {
        visible.current = entry?.isIntersecting ?? false;
        if (visible.current) loadMore();
      },
      { root: root.current, rootMargin: "0px 0px 320px 0px" },
    );
    observer.observe(target);
    return () => observer.disconnect();
  }, [loadMore, root, sentinel]);
  useEffect(() => {
    if (status === "CanLoadMore" && visible.current) loadMore();
  }, [loadMore, status]);
}

function useConnectionState(): EmbeddedConnectionState {
  return useSyncExternalStore(subscribeToConnectionState, readConnectionState, readConnectionState);
}

function subscribeToConnectionState(listener: () => void): () => void {
  return client.connection.subscribe(listener);
}

function readConnectionState(): EmbeddedConnectionState {
  return client.connection.get();
}

function UploadStatus(props: {
  connection: EmbeddedConnectionState;
  notice: UploadNotice;
}): ReactElement {
  const { connection, notice } = props;
  const offline =
    connection.replication.status === "offline" || connection.replication.status === "closed";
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

/**
 * The local store was written by an older release. Its layout cannot be read here, so writes it
 * never sent cannot be offered to the deployment; resetting discards them for good.
 */
function OlderStoreNotice(): ReactElement {
  const [confirming, setConfirming] = useState(false);
  const [resetting, setResetting] = useState(false);
  const [failure, setFailure] = useState<string | null>(null);
  const reset = async () => {
    setResetting(true);
    try {
      await client.reset();
    } catch (error) {
      setFailure(errorMessage(error));
      setResetting(false);
    }
  };
  return (
    <div className="documentListEmpty" role="alert">
      <p>This local data is from an older version and can't be opened.</p>
      {confirming ? (
        <>
          <p>
            It may hold changes that never synced. They can't be recovered across this version
            change: resetting deletes them from this device for good.
          </p>
          <button type="button" disabled={resetting} onClick={() => void reset()}>
            {resetting ? "Resetting…" : "Delete local data and reset"}
          </button>
          <button type="button" disabled={resetting} onClick={() => setConfirming(false)}>
            Cancel
          </button>
        </>
      ) : (
        <button type="button" onClick={() => setConfirming(true)}>
          Reset local data
        </button>
      )}
      {failure === null ? null : <p>{failure}</p>}
    </div>
  );
}

function RemoteStatus(props: {
  body: EditorStatus | null;
  connection: EmbeddedConnectionState;
}): ReactElement | null {
  const { body, connection } = props;
  const replication = connection.replication;
  if (replication.status === "disabled") return null;
  const failure =
    body?.error?.message ??
    (replication.status === "error" || replication.status === "blocked"
      ? replication.error.message
      : undefined);
  const label = failure
    ? "Save failed"
    : body?.queued
      ? "Saving locally"
      : // A write the deployment has not settled is still syncing, whether or not the body has
        // seen its rows come back.
        body?.draft || (replication.status === "online" && replication.sync === "queued")
        ? replication.status === "offline" || replication.status === "closed"
          ? "Saved locally · queued"
          : "Saved locally · syncing"
        : replication.status === "online"
          ? "Synced"
          : replication.status === "offline"
            ? "Offline"
            : replication.status === "starting"
              ? "Connecting"
              : replication.status === "closed"
                ? "Offline"
                : replication.status === "blocked"
                  ? "Local store failed"
                  : "Sync error";
  const icon = failure ? (
    <TriangleAlert size={15} />
  ) : body?.queued ? (
    <Loader2 className="animate-spin" size={15} />
  ) : body?.draft ? (
    <CloudUpload size={15} strokeWidth={2} />
  ) : replication.status === "online" ? (
    <Cloud size={15} strokeWidth={2} />
  ) : replication.status === "starting" ? (
    <Loader2 className="animate-spin" size={15} />
  ) : replication.status === "offline" || replication.status === "closed" ? (
    <CloudOff size={15} strokeWidth={2} />
  ) : (
    <TriangleAlert size={15} />
  );
  return (
    <span
      className={`syncStatus syncStatus--${replication.status}`}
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

function EmptyDocumentState(props: {
  query: QueryState<unknown>["query"];
  onCreate: () => void;
}): ReactElement {
  const loading = props.query === "loading";
  const failed = props.query === "failed";
  return (
    <div className="emptyDocumentState">
      <div>
        <FileText size={18} />
        <h1>
          {loading
            ? "Loading documents"
            : failed
              ? "Documents unavailable"
              : "No document selected"}
        </h1>
        <p>
          {loading
            ? "Checking the local store."
            : failed
              ? "The local store could not be read."
              : "Create a document to start writing locally."}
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

function HistoryModal(props: {
  busy: boolean;
  currentRev: EmbeddedRev | null;
  currentTitle: string;
  document: DocumentSummary | null;
  error: string | null;
  onClose: () => void;
  onCreateSnapshot: () => void;
  onRefresh: () => void;
  onRestore: () => void;
  onSelect: (rev: EmbeddedRev) => void;
  onSelectCurrent: () => void;
  preview: HistoryPreview | null;
  groups: HistoryGroup[];
  selectedRevId: string | null;
}): ReactElement {
  const viewingDraft = props.selectedRevId === null;
  const loadingSelectedVersion =
    props.selectedRevId !== null && props.preview === null && props.busy;
  const canRestore = props.preview !== null && props.preview.rev.status !== "current";
  const detailTitle = props.currentTitle || "Untitled";
  const detailTime = props.preview
    ? `Snapshot from ${formatTime(props.preview.createdAt)}`
    : loadingSelectedVersion
      ? "Loading snapshot"
      : "Live local document";

  useEffect(() => {
    const closeOnEscape = (event: KeyboardEvent): void => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      props.onClose();
    };
    document.addEventListener("keydown", closeOnEscape, true);
    return () => document.removeEventListener("keydown", closeOnEscape, true);
  }, [props.onClose]);

  return (
    <div
      className="historyModal"
      role="dialog"
      aria-modal="true"
      aria-label="Snapshot history"
      onPointerDown={(event) => {
        if (!(event.target instanceof Element)) return;
        if (!event.target.closest(".historyModalShell")) props.onClose();
      }}
    >
      <div className="historyModalBackdrop" aria-hidden="true" onClick={props.onClose} />
      <div
        className="historyModalShell panel"
        data-mobile-view={props.selectedRevId === null ? "list" : "preview"}
      >
        <div className="historyPreview">
          <div className="panelHeader">
            <button
              className="iconButton mobileHistoryPreviewBack"
              type="button"
              aria-label="Back to snapshot history"
              onClick={props.onSelectCurrent}
            >
              <ArrowLeft size={18} />
            </button>
            <div className="historyPreviewTitle">
              <h2>{detailTitle}</h2>
              <p>{detailTime}</p>
            </div>
            {canRestore ? (
              <button
                className="iconButton mobileHistoryRestore"
                type="button"
                disabled={props.busy}
                aria-label="Restore snapshot"
                onClick={props.onRestore}
              >
                <RotateCcw size={17} />
              </button>
            ) : null}
          </div>
          <div className="historyPreviewBody">
            {loadingSelectedVersion ? (
              <div className="historyLoading">
                <Loader2 className="animate-spin" size={16} />
                Loading snapshot
              </div>
            ) : (
              <SnapshotFields document={props.document} preview={props.preview} />
            )}
          </div>
        </div>

        <aside className="historySidebar">
          <div className="panelHeader">
            <div>
              <h2>Snapshot history</h2>
              <p>
                {props.groups.length} {props.groups.length === 1 ? "entry" : "entries"}
              </p>
            </div>
            <button
              className="iconButton"
              type="button"
              aria-label="Close snapshot history"
              onClick={props.onClose}
            >
              <X size={16} />
            </button>
          </div>

          <div className="historyToolbar">
            <button
              className="primaryCommand"
              type="button"
              disabled={props.busy}
              onClick={props.onCreateSnapshot}
            >
              {props.busy ? <Loader2 className="animate-spin" size={15} /> : <Save size={15} />}
              Create snapshot
            </button>
            <button
              className="iconButton"
              type="button"
              onClick={props.onRefresh}
              aria-label="Refresh history"
              title="Refresh"
            >
              <History size={15} />
            </button>
          </div>

          <div className="historyRows">
            {props.error ? <div className="historyError">{props.error}</div> : null}
            <p className="historyGroupLabel">Live</p>
            <button
              className={["historyRow", viewingDraft ? "active" : ""].join(" ")}
              type="button"
              onClick={props.onSelectCurrent}
            >
              <FileText size={15} />
              <span>
                <strong>Current document</strong>
                <small>
                  {props.currentRev
                    ? `Updated ${formatTime(props.currentRev.updatedTime)}`
                    : "No snapshot baseline yet"}
                </small>
              </span>
            </button>

            <p className="historyGroupLabel">Snapshots</p>
            <div>
              {props.groups.map((group) => (
                <button
                  key={group.rev.revId}
                  type="button"
                  className={[
                    "historyRow",
                    props.selectedRevId === group.rev.revId ? "active" : "",
                  ].join(" ")}
                  onClick={() => props.onSelect(group.rev)}
                >
                  {group.kind === "activity" ? <Clock3 size={15} /> : <Save size={15} />}
                  <span>
                    <strong>{historyGroupTitle(group)}</strong>
                    <small>{historyGroupSubtitle(group)}</small>
                  </span>
                </button>
              ))}
              {props.groups.length === 0 ? <p className="historyEmpty">No snapshots yet.</p> : null}
            </div>
          </div>

          <div className="historyActions">
            {canRestore ? (
              <button
                className="primaryCommand"
                type="button"
                disabled={props.busy}
                onClick={props.onRestore}
              >
                <RotateCcw size={15} />
                Restore snapshot
              </button>
            ) : (
              <p>
                {props.selectedRevId === null
                  ? "Select a snapshot to preview or restore it."
                  : loadingSelectedVersion
                    ? "Loading selected snapshot."
                    : "Selected snapshot could not be restored."}
              </p>
            )}
          </div>
        </aside>
      </div>
    </div>
  );
}

function SnapshotFields(props: {
  document: DocumentSummary | null;
  preview: HistoryPreview | null;
}): ReactElement {
  const { document, preview } = props;
  const rows: Array<{ label: string; value: string }> = preview
    ? [{ label: "updatedAt", value: formatTime(preview.updatedAt) }]
    : document
      ? [
          { label: "title", value: document.title || "—" },
          { label: "updatedAt", value: formatTime(document.updatedAt) },
        ]
      : [];
  return (
    <article className="mx-auto max-w-3xl px-8 py-12 md:px-12">
      <h2 className="mb-6 font-display text-2xl font-bold leading-tight text-content-primary">
        {preview ? "Snapshot contents" : "Live document"}
      </h2>
      <dl className="mb-8 grid grid-cols-[8rem_1fr] gap-y-2 text-[0.95rem] leading-7">
        {rows.map((row) => (
          <Fragment key={row.label}>
            <dt className="text-content-tertiary">{row.label}</dt>
            <dd className="truncate text-content-secondary">{row.value}</dd>
          </Fragment>
        ))}
      </dl>
      {preview ? (
        <>
          <h3 className="mb-3 font-display text-lg font-bold text-content-primary">
            Collaborative fields
          </h3>
          {preview.merge.length === 0 ? (
            <p className="text-[0.95rem] leading-7 text-content-secondary">
              This revision captured no collaborative field state.
            </p>
          ) : (
            <dl className="grid grid-cols-[8rem_1fr] gap-y-2 text-[0.95rem] leading-7">
              {preview.merge.map((field) => (
                <Fragment key={field.field}>
                  <dt className="text-content-tertiary">
                    {field.field} · {field.kind}
                  </dt>
                  <dd className="truncate font-mono text-xs text-content-secondary">
                    {field.hash}
                  </dd>
                </Fragment>
              ))}
            </dl>
          )}
          <p className="mt-8 text-[0.95rem] leading-7 text-content-tertiary">
            Restoring reinstates these fields from their retained bytes. They are stored as causal
            history addressed by digest, not as a value a query can return, so there is nothing to
            preview here.
          </p>
        </>
      ) : (
        <p className="text-[0.95rem] leading-7 text-content-tertiary">
          Create a snapshot to retain the current title and body alongside this metadata.
        </p>
      )}
    </article>
  );
}

function sortRevs(list: readonly EmbeddedRev[]): EmbeddedRev[] {
  return [...list].sort((a, b) => b.updatedTime - a.updatedTime);
}

function revisionFromWire(revision: EmbeddedRevision): EmbeddedRev {
  const conflict =
    revision.origin === "conflict" ||
    revision.origin === "rejected" ||
    revision.origin === "displaced";
  return {
    revId: revision.revId,
    rootId: revision.groupId,
    origin:
      revision.origin === "savepoint"
        ? "savepoint"
        : revision.origin === "displaced"
          ? "set"
          : "reroot",
    status: revision.status === "active" ? "current" : conflict ? "conflict" : "archived",
    updatedTime: revision.createdAt,
  };
}

function currentRevFromList(list: readonly EmbeddedRev[]): EmbeddedRev | null {
  return list.find((rev) => rev.status === "current") ?? null;
}

function groupSavedRevs(list: readonly EmbeddedRev[]): HistoryGroup[] {
  const saved = list.filter((rev) => rev.status !== "current");
  const groups: HistoryGroup[] = [];
  for (const rev of saved) {
    const previous = groups[groups.length - 1];
    const kind = revGroupKind(rev);
    if (
      kind === "activity" &&
      previous &&
      previous.kind === "activity" &&
      previous.rev.rootId === rev.rootId
    ) {
      previous.count += 1;
      previous.earliestTime = rev.updatedTime;
      continue;
    }
    groups.push({
      count: 1,
      latestTime: rev.updatedTime,
      earliestTime: rev.updatedTime,
      kind,
      rev,
    });
  }
  return groups;
}

function revGroupKind(rev: EmbeddedRev): HistoryGroup["kind"] {
  if (rev.status === "conflict") return "conflict";
  if (rev.origin === "edit" || rev.origin === "peer") return "activity";
  if (rev.origin === "reroot" || rev.origin === "set") return "restore";
  return "snapshot";
}

function historyGroupTitle(group: HistoryGroup): string {
  switch (group.kind) {
    case "activity":
      return group.count > 1 ? `${group.count} edits` : "Edit";
    case "conflict":
      return "Conflict copy";
    case "restore":
      return "Restored version";
    default:
      return "Snapshot";
  }
}

function historyGroupSubtitle(group: HistoryGroup): string {
  if (group.kind === "activity" && group.count > 1) {
    const earliest = formatTime(group.earliestTime);
    const latest = formatTime(group.latestTime);
    return earliest === latest ? latest : `${earliest} – ${latest}`;
  }
  return formatTime(group.latestTime);
}

function previewFromRevision(revision: EmbeddedRevision, fallback?: EmbeddedRev): HistoryPreview {
  const rev = fallback ?? revisionFromWire(revision);
  const value = revision.value ?? {};
  return {
    createdAt: fallback?.updatedTime ?? rev.updatedTime,
    merge: revision.merge ?? [],
    rev,
    updatedAt: typeof value.updatedAt === "number" ? value.updatedAt : rev.updatedTime,
  };
}

function formatTime(value: number): string {
  return timeFormatter.format(value);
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

async function uploadResponseError(response: Response): Promise<string> {
  try {
    const body = (await response.json()) as { error?: unknown };
    if (typeof body.error === "string") return body.error;
  } catch {}
  return `File upload failed with status ${response.status}.`;
}

function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}
