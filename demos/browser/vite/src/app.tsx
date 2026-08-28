import {
  Fragment,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import type { ReactElement } from "react";
import type { Block, PartialBlock } from "@blocknote/core";
import { filterSuggestionItems } from "@blocknote/core/extensions";
import { BlockNoteView } from "@blocknote/ariakit";
import {
  getDefaultReactSlashMenuItems,
  useCreateBlockNote,
  useEditorChange,
} from "@blocknote/react";
import type { FunctionReference } from "convex/server";
import { updateLoroToPmState, type LoroDocType } from "loro-prosemirror";
import {
  ArrowLeft,
  ChevronDown,
  ChevronRight,
  CircleCheck,
  Clock3,
  Cloud,
  CloudOff,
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
  createConvexEmbeddedUploadFetch,
  type EmbeddedConnectionState,
} from "@estifanos-sh/convex-embedded/browser";
import { createTextField } from "@estifanos-sh/convex-embedded/text";
import type { TextFieldWriter } from "@estifanos-sh/convex-embedded/text";

import { api } from "~convex/_generated/api";
import type { Id } from "~convex/_generated/dataModel";
import { pinned as pinnedDocumentsQuery, toggle as togglePinMutation } from "~local/pins";
import {
  expanded as expandedDocumentsQuery,
  toggleExpanded as toggleExpandedMutation,
} from "~local/view";
import {
  carryPendingEdits,
  debounceEditorCommits,
  loroBodyExtension,
  openBodyDocument,
  type BodyHandle,
  type CommitWindow,
} from "./lib/body";
import { client, subscribeBrowserDebug } from "./lib/client";
import { readQuery, type QueryState } from "./lib/query";

const createDocumentMutation = api.documents.write;
const getDocument = api.documents.read;
const listDocuments = api.documents.read;
const writeDocumentMutation = api.documents.write;
const createRevMutation = api.rev.create;
const listRevsQuery = api.rev.list;
const getRevQuery = api.rev.get;
const restoreRevMutation = api.rev.restore;
const removeDocumentMutation = api.documents.del;
const fileAttachMutation = api.files.attach;
const fileUploadUrlMutation = api.files.generateUploadUrl;
const fileHostedUrlQuery = api.remote.hostedUrl;
const fileUrlQuery = api.files.resolve;
const embeddedFilePath = "/__convex_embedded/file/";
const uploadFetch = createConvexEmbeddedUploadFetch(client);

type StoredDoc = Record<string, unknown>;

type CrdtFieldWire = {
  field: string;
  kind: "text" | "count" | "loro" | "set";
  hash: string;
};

type RevisionWire = {
  revId: string;
  groupId: string;
  origin: "savepoint" | "conflict" | "rejected" | "displaced" | "delete";
  status: "active" | "retained" | "acknowledged";
  createdAt: number;
  deleted: boolean;
  crdt?: CrdtFieldWire[];
  value?: StoredDoc;
};

type EmbeddedRev = {
  revId: string;
  rootId: string;
  origin: "edit" | "peer" | "reroot" | "set" | "savepoint";
  status: "current" | "archived" | "conflict";
  updatedTime: number;
};

type DocumentSummary = {
  _creationTime: number;
  _id: Id<"documents">;
  slug: string;
  title: string;
  updatedAt: number;
};

/**
 * A revision keeps CRDT fields as restorable bytes addressed by digest, never as a value a query
 * can return, so a snapshot is described by its fields rather than previewed as a document.
 */
type HistoryPreview = {
  createdAt: number;
  crdt: CrdtFieldWire[];
  rev: EmbeddedRev;
  slug: string;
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
  phase: "saving" | "local" | "syncing" | "synced" | "failed";
  token?: string;
};

type SlashPaletteState = { blockId: string; query: string; x: number; y: number };
type SlashPaletteItem = ReturnType<typeof getDefaultReactSlashMenuItems>[number];
type MediaBlockType = "audio" | "file" | "image" | "video";
type PendingUploadBlock = {
  blockId: string;
  documentId: Id<"documents">;
  type: MediaBlockType;
};

/**
 * One live structural body document.
 *
 * `epoch` counts documents this handle has produced, so `0` is the one the handle opened with.
 * `generation` counts them across handles and never repeats, so it alone identifies a binding.
 */
type BodyBinding = {
  doc: LoroDocType;
  documentId: Id<"documents">;
  epoch: number;
  generation: number;
};

const uploadAccept = "image/*,audio/*,video/*,application/pdf,text/plain";
const mediaUploadAccept: Record<MediaBlockType, string> = {
  audio: "audio/*",
  file: "*/*",
  image: "image/*",
  video: "video/*",
};

const emptyBlocks: PartialBlock[] = [{ type: "paragraph", content: "" }];
const reselectGraceMs = 1_500;

export function App(): ReactElement {
  const [selectedDocumentId, setSelectedDocumentId] = useState<Id<"documents"> | null>(null);
  const selectedDocumentIdRef = useRef(selectedDocumentId);
  selectedDocumentIdRef.current = selectedDocumentId;
  const [appError, setAppError] = useState<string | null>(null);
  const reportError = useCallback((message: string) => setAppError(message), []);
  const [uploadNotice, setUploadNotice] = useState<UploadNotice | null>(null);
  const uploadNoticeRef = useRef<UploadNotice | null>(null);
  const uploadVerifyRef = useRef<string | null>(null);
  const uploadInputRef = useRef<HTMLInputElement | null>(null);
  const pendingUploadBlockRef = useRef<PendingUploadBlock | null>(null);
  const documentPanelRef = useRef<HTMLElement | null>(null);
  const slashFrameRef = useRef<number | undefined>(undefined);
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
      writeUploadNotice({ fileName: file.name, phase: "saving" });
      try {
        const uploadUrl = (await client.mutation(fileUploadUrlMutation, {})) as string;
        const response = await uploadFetch(uploadUrl, {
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
        await client.mutation(fileAttachMutation, {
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
    const resolved = (await client.query(fileUrlQuery, { token })) as string | null;
    if (resolved !== null && isLocalFileUrl(resolved)) return resolved;
    const hosted = new URL("/attachment", globalThis.location.origin);
    hosted.searchParams.set("token", token);
    return hosted.href;
  }, []);

  const [bodyReopenNonce, setBodyReopenNonce] = useState(0);
  const body = useBodyDocument(selectedDocumentId, bodyReopenNonce, reportError);
  const binding = body.binding;
  const bodyPending = body.pending;
  const editorFocusedRef = useRef(false);
  // The undo manager and the sync plugin both capture a document and its peer, so a rewound
  // identity has to reach them as a new editor rather than as a swapped field. `generation` counts
  // every document this component has been handed: a per-handle epoch restarts at zero when the
  // handle is reopened, which would leave a replaced document sharing the retired one's key and the
  // editor bound to a session nothing reads any more.
  const bodyKey = binding ? `${binding.documentId}:${binding.epoch}` : "unbound";
  const editor = useCreateBlockNote(
    {
      disableExtensions: binding ? ["history"] : undefined,
      extensions: binding ? [loroBodyExtension(binding.doc)] : undefined,
      initialContent: emptyBlocks,
      resolveFileUrl,
      uploadFile,
    },
    [bodyKey, resolveFileUrl, uploadFile],
  );
  (globalThis as unknown as { __demoEditor?: unknown }).__demoEditor = editor;
  const [slashPalette, setSlashPalette] = useState<SlashPaletteState | null>(null);
  const [slashIndex, setSlashIndex] = useState(0);
  const slashItems = useMemo(
    () =>
      slashPalette
        ? filterSuggestionItems(getDefaultReactSlashMenuItems(editor), slashPalette.query)
        : [],
    [editor, slashPalette],
  );
  const [mobilePane, setMobilePane] = useState<"documents" | "editor">("documents");
  const documentsQuery = useEmbeddedQuery<DocumentSummary[]>(
    listDocuments,
    useMemo(() => ({}), []),
  );
  const selectedDocumentQuery = useEmbeddedQuery<DocumentSummary[]>(
    getDocument,
    useMemo(() => (selectedDocumentId ? { id: selectedDocumentId } : {}), [selectedDocumentId]),
    selectedDocumentId !== null,
  );
  const pinnedQuery = usePinnedDocumentIds();
  const pinnedIds = useMemo(
    () => new Set(pinnedQuery.query === "ready" ? pinnedQuery.value : []),
    [pinnedQuery],
  );
  const togglePin = useCallback(async (documentId: Id<"documents">) => {
    try {
      await client.mutation(togglePinMutation, { documentId });
    } catch (error) {
      setAppError(errorMessage(error));
    }
  }, []);
  const expandedQuery = useExpandedDocumentIds();
  const expandedIds = useMemo(
    () => new Set(expandedQuery.query === "ready" ? expandedQuery.value : []),
    [expandedQuery],
  );
  const toggleExpanded = useCallback(async (documentId: Id<"documents">) => {
    try {
      await client.mutation(toggleExpandedMutation, { documentId });
    } catch (error) {
      setAppError(errorMessage(error));
    }
  }, []);
  const connection = useConnectionState();
  const bootError =
    connection.local.status === "failed" ? connection.local.error.message : undefined;
  const queriedDocuments = documentsQuery.query === "ready" ? documentsQuery.value : [];
  const documentsError =
    documentsQuery.query === "failed"
      ? documentsQuery.error
      : selectedDocumentQuery.query === "failed"
        ? selectedDocumentQuery.error
        : undefined;
  const [createdFallback, setCreatedFallback] = useState<DocumentSummary | null>(null);
  const [searchQuery, setSearchQuery] = useState("");
  const [historyOpen, setHistoryOpen] = useState(false);
  const [deleteOpen, setDeleteOpen] = useState(false);
  const [deleteBusy, setDeleteBusy] = useState(false);
  const [revs, setRevs] = useState<EmbeddedRev[]>([]);
  const [preview, setPreview] = useState<HistoryPreview | null>(null);
  const [selectedHistoryRevId, setSelectedHistoryRevId] = useState<string | null>(null);
  const [historyBusy, setHistoryBusy] = useState(false);
  const [titleDraft, setTitleDraft] = useState("");
  const titleFieldRef = useRef<TextFieldWriter | null>(null);
  const titleDocIdRef = useRef<Id<"documents"> | null>(null);
  const queryTitlesRef = useRef(new Map<Id<"documents">, string>());
  const settlingRef = useRef(false);
  const previewCacheRef = useRef(new Map<string, HistoryPreview>());
  const selectedHistoryRevIdRef = useRef<string | null>(null);
  const snapshotPendingRef = useRef(false);
  const documents = queriedDocuments;
  const orderedDocuments = useMemo(() => {
    if (pinnedIds.size === 0) return documents;
    return [
      ...documents.filter((document) => pinnedIds.has(document._id)),
      ...documents.filter((document) => !pinnedIds.has(document._id)),
    ];
  }, [documents, pinnedIds]);

  useEffect(
    () =>
      client.subscribeToConnectionState((connection) => {
        const current = uploadNoticeRef.current;
        if (current === null || current.phase === "failed" || current.phase === "synced") return;
        if (
          connection.replication.status === "online" &&
          connection.replication.sync === "pending" &&
          current.phase === "local"
        ) {
          writeUploadNotice({ ...current, phase: "syncing" });
          return;
        }
        if (
          connection.replication.status === "online" &&
          connection.replication.sync === "idle" &&
          current.phase !== "saving" &&
          current.token !== undefined &&
          uploadVerifyRef.current !== current.token
        ) {
          const { fileName, token } = current;
          uploadVerifyRef.current = token;
          void client
            .query(fileHostedUrlQuery, { token })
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

  // A push rebases the local rows against the server's answer, and a list read taken inside that
  // window omits rows that are about to come back. Re-selecting on such a snapshot moves the user
  // onto another document and discards the title they were typing, so an absence only counts as a
  // deletion once it outlives the window. Every list change restarts the wait, so a row that
  // reappears never reaches the fallback.
  useEffect(() => {
    if (!documents.length) return;
    if (createdFallback && documents.some((item) => item._id === createdFallback._id)) {
      setCreatedFallback(null);
    }
    const present = (id: Id<"documents">): boolean =>
      documents.some((item) => item._id === id) || createdFallback?._id === id;
    const fallback = (): Id<"documents"> | null =>
      orderedDocuments[0]?._id ?? createdFallback?._id ?? null;
    if (selectedDocumentId === null) {
      setSelectedDocumentId(fallback());
      return;
    }
    if (present(selectedDocumentId)) return;
    const reselect = window.setTimeout(() => {
      setSelectedDocumentId((current) =>
        current !== null && present(current) ? current : fallback(),
      );
    }, reselectGraceMs);
    return () => window.clearTimeout(reselect);
  }, [createdFallback, documents, orderedDocuments, selectedDocumentId]);

  // `LoroSyncPlugin` initializes an untouched field by deleting the whole ProseMirror document,
  // which leaves BlockNote's required block structure mangled and its node mapping empty; the
  // first keystroke then rewrites the whole tree and the editor accepts nothing after it. Seeding
  // the field from the editor's own valid initial document keeps the plugin on its non-empty
  // path. This must be a layout effect: the plugin schedules that initialization on a macrotask
  // from the view it creates during commit, and a passive effect can run after it.
  useLayoutEffect(() => {
    if (binding === null || binding.doc.getMap("doc").size > 0) return;
    updateLoroToPmState(binding.doc, new Map(), editor.prosemirrorState);
  }, [binding, editor]);

  // Toggling `isEditable` while a rebind is in flight would clear `contenteditable` and drop every
  // keystroke of that window on the floor, so editability tracks the binding alone.
  useEffect(() => {
    editor.isEditable = binding !== null;
  }, [binding, editor]);

  useEffect(() => {
    const onFocusIn = (event: FocusEvent): void => {
      editorFocusedRef.current =
        event.target instanceof Element && event.target.closest(".bn-editor") !== null;
    };
    document.addEventListener("focusin", onFocusIn);
    return () => document.removeEventListener("focusin", onFocusIn);
  }, []);

  // A replicated insert keeps its provisional row id only until the push is acknowledged, so the
  // document the user just created is rebound once under its durable id. Carry the caret across
  // that rebind: a rebuilt editor that silently drops focus reads exactly like lost keystrokes.
  useEffect(() => {
    if (binding === null || bodyPending || !editorFocusedRef.current) return;
    const restore = window.setTimeout(() => {
      const last = editor.document.at(-1);
      if (last) editor.setTextCursorPosition(last, "end");
      editor.focus();
    }, 0);
    return () => window.clearTimeout(restore);
  }, [binding, bodyPending, editor]);

  useEffect(() => {
    if (selectedDocumentId === null) {
      titleFieldRef.current = null;
      return;
    }
    const docId = selectedDocumentId;
    const field = createTextField<DocumentSummary>({
      read: () => queryTitlesRef.current.get(docId) ?? "",
      write: async (splice, base) => {
        const result = (await client.mutation(writeDocumentMutation, {
          id: docId,
          splices: [{ base, delete: splice.delete, index: splice.index, insert: splice.insert }],
        })) as DocumentSummary;
        // The watched query trails its own local write, so `read` must be advanced here: the next
        // diff is computed against it, and a stale base splices against a value that no longer
        // exists.
        queryTitlesRef.current.set(docId, result.title);
        return result;
      },
      extract: (result) => result.title,
    });
    titleFieldRef.current = field;
    return () => {
      field.flush();
      field.close();
      if (titleFieldRef.current === field) titleFieldRef.current = null;
    };
  }, [selectedDocumentId]);

  useEffect(() => {
    if (!selectedDocument) return;
    queryTitlesRef.current.set(selectedDocument._id, selectedDocument.title);
    const field = titleFieldRef.current;
    const switching = titleDocIdRef.current !== selectedDocument._id;
    titleDocIdRef.current = selectedDocument._id;
    // An in-flight local edit is the newer value; overwriting the input with the arriving one is
    // exactly how a keystroke disappears.
    if (switching || field === null || !field.isDirty) setTitleDraft(selectedDocument.title);
    field?.adopt(selectedDocument.title);
  }, [selectedDocument]);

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
    const result = (await client.query(listRevsQuery, {
      where: { id: selectedDocument._id },
      paginationOpts: { cursor: null, numItems: 256 },
    })) as { page: RevisionWire[] };
    setRevs(sortRevs(result.page.map(revisionFromWire)));
  }, [selectedDocument]);

  useEffect(() => {
    if (!selectedDocument || !historyOpen || !historyConnected) return;
    void refreshHistory().catch((error) => setAppError(errorMessage(error)));
  }, [historyConnected, historyOpen, refreshHistory, selectedDocument]);

  useEffect(() => {
    if (!selectedDocument || !historyOpen || !historyConnected) return;
    const watch = client.watchQuery(listRevsQuery, {
      where: { id: selectedDocument._id },
      paginationOpts: { cursor: null, numItems: 256 },
    });
    const read = () => {
      try {
        const result = watch.localQueryResult() as { page: RevisionWire[] } | undefined;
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
    await titleFieldRef.current?.settle();
  }, []);

  const watchTitleSettle = useCallback(() => {
    const field = titleFieldRef.current;
    if (field === null || settlingRef.current) return;
    if (!field.isDirty && !field.isSettling) return;
    settlingRef.current = true;
    void field
      .settle()
      .catch((error: unknown) => setAppError(errorMessage(error)))
      .finally(() => {
        settlingRef.current = false;
      });
  }, []);

  const updateSlashPalette = useCallback(
    (currentEditor: typeof editor) => {
      const query = slashQueryFromEditor(currentEditor);
      if (slashFrameRef.current !== undefined) window.cancelAnimationFrame(slashFrameRef.current);
      if (query === null) {
        setSlashPalette(null);
        return;
      }
      const blockId = currentEditor.getTextCursorPosition().block.id;
      slashFrameRef.current = window.requestAnimationFrame(() => {
        const panel = documentPanelRef.current?.getBoundingClientRect();
        const selection = window.getSelection();
        const cursor =
          selection && selection.rangeCount > 0
            ? selection.getRangeAt(0).getBoundingClientRect()
            : undefined;
        const panelWidth = panel?.width ?? window.innerWidth;
        const panelHeight = panel?.height ?? window.innerHeight;
        const x = Math.max(
          12,
          Math.min(
            (cursor?.left ?? (panel?.left ?? 0) + 48) - (panel?.left ?? 0),
            panelWidth - 372,
          ),
        );
        const y = Math.max(
          70,
          Math.min(
            (cursor?.bottom ?? (panel?.top ?? 0) + 120) - (panel?.top ?? 0) + 8,
            panelHeight - 340,
          ),
        );
        setSlashPalette((current) => {
          if (current?.query !== query || current.blockId !== blockId) setSlashIndex(0);
          return { blockId, query, x, y };
        });
      });
    },
    [editor],
  );

  const runSlashItem = useCallback(
    (item: SlashPaletteItem) => {
      const block =
        (slashPalette ? editor.getBlock(slashPalette.blockId) : undefined) ??
        editor.getTextCursorPosition().block;
      editor.setTextCursorPosition(block);
      setSlashPalette(null);
      const menu = editor.dictionary.slash_menu;
      const mediaType: MediaBlockType | null =
        item.title === menu.image.title
          ? "image"
          : item.title === menu.video.title
            ? "video"
            : item.title === menu.audio.title
              ? "audio"
              : item.title === menu.file.title
                ? "file"
                : null;
      if (mediaType !== null) {
        const documentId = selectedDocumentIdRef.current;
        if (documentId === null) return;
        editor.updateBlock(block, { content: "" });
        pendingUploadBlockRef.current = { blockId: block.id, documentId, type: mediaType };
        const input = uploadInputRef.current;
        if (input !== null) {
          input.accept = mediaUploadAccept[mediaType];
          input.click();
        }
        return;
      }
      if (slashPalette?.query) editor.updateBlock(block, { content: "/" });
      item.onItemClick();
    },
    [editor, slashPalette],
  );

  useEffect(() => {
    if (slashPalette === null) return;
    const onKeyDown = (event: KeyboardEvent): void => {
      if (event.key === "Escape") {
        event.preventDefault();
        setSlashPalette(null);
      } else if (event.key === "ArrowDown" && slashItems.length > 0) {
        event.preventDefault();
        setSlashIndex((current) => (current + 1) % slashItems.length);
      } else if (event.key === "ArrowUp" && slashItems.length > 0) {
        event.preventDefault();
        setSlashIndex((current) => (current - 1 + slashItems.length) % slashItems.length);
      } else if (event.key === "Enter" && slashItems[slashIndex]) {
        event.preventDefault();
        runSlashItem(slashItems[slashIndex]);
      }
    };
    document.addEventListener("keydown", onKeyDown, true);
    return () => document.removeEventListener("keydown", onKeyDown, true);
  }, [runSlashItem, slashIndex, slashItems, slashPalette]);

  useEditorChange((currentEditor) => {
    if (binding === null) return;
    updateSlashPalette(currentEditor);
  }, editor);

  useEffect(() => {
    return () => {
      if (slashFrameRef.current !== undefined) window.cancelAnimationFrame(slashFrameRef.current);
    };
  }, []);

  const flushBodyCommits = body.flushCommits;
  useEffect(() => {
    const flush = (): void => {
      titleFieldRef.current?.flush();
      flushBodyCommits();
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
    if (documentsQuery.query !== "ready") return;
    setAppError(null);
    try {
      const created = (await client.mutation(createDocumentMutation, {})) as DocumentSummary;
      setCreatedFallback(created);
      setSelectedDocumentId(created._id);
      setMobilePane("editor");
      setSearchQuery("");
    } catch (error) {
      setAppError(errorMessage(error));
    }
  }, [documentsQuery.query]);

  const insertUploadedFile = useCallback(
    async (file: File) => {
      if (!selectedDocument) return;
      const pendingBlock = pendingUploadBlockRef.current;
      const documentId = pendingBlock?.documentId ?? selectedDocument._id;
      const anchor = pendingBlock === null ? editor.getTextCursorPosition().block : null;
      setAppError(null);
      try {
        const url = await uploadFile(file);
        if (selectedDocumentIdRef.current !== documentId) {
          throw new Error("The active document changed before the file was inserted.");
        }
        if (pendingBlock !== null) {
          editor.updateBlock(pendingBlock.blockId, {
            type: pendingBlock.type,
            props: { name: file.name, url },
          } as PartialBlock);
          return;
        }
        const type = file.type.startsWith("image/")
          ? "image"
          : file.type.startsWith("audio/")
            ? "audio"
            : file.type.startsWith("video/")
              ? "video"
              : "file";
        editor.insertBlocks(
          [
            {
              type,
              props: { name: file.name, url },
            } as PartialBlock,
          ],
          anchor!,
          "after",
        );
      } catch (error) {
        setAppError(errorMessage(error));
      } finally {
        pendingUploadBlockRef.current = null;
        if (uploadInputRef.current) {
          uploadInputRef.current.accept = uploadAccept;
          uploadInputRef.current.value = "";
        }
      }
    },
    [editor, selectedDocument, uploadFile],
  );

  const closeBody = body.close;
  const deleteDocument = useCallback(async () => {
    if (!selectedDocument) return;
    setDeleteBusy(true);
    setAppError(null);
    const selectedIndex = documents.findIndex((item) => item._id === selectedDocument._id);
    const nextDocument = documents[selectedIndex + 1] ?? documents[selectedIndex - 1] ?? null;
    try {
      await settleTitle();
      // Close before the row disappears: an open handle whose capability query starts throwing
      // reports a write failure for a document the user deliberately removed.
      await closeBody();
      await client.mutation(removeDocumentMutation, { id: selectedDocument._id });
      setSelectedDocumentId(nextDocument?._id ?? null);
      setMobilePane(nextDocument ? "editor" : "documents");
      if (createdFallback?._id === selectedDocument._id) setCreatedFallback(null);
      setHistoryOpen(false);
      setDeleteOpen(false);
    } catch (error) {
      setAppError(errorMessage(error));
    } finally {
      setDeleteBusy(false);
    }
  }, [closeBody, createdFallback, documents, selectedDocument, settleTitle]);

  const flushBody = body.flush;
  const createSnapshot = useCallback(async () => {
    if (!selectedDocument || snapshotPendingRef.current) return;
    snapshotPendingRef.current = true;
    setHistoryBusy(true);
    setAppError(null);
    try {
      await flushBody();
      await settleTitle();
      const revision = (await client.mutation(createRevMutation, {
        id: selectedDocument._id,
      })) as RevisionWire;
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
        const revision = (await client.query(getRevQuery, {
          id: selectedDocument._id,
          revId: rev.revId,
        })) as RevisionWire | null;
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
      await client.mutation(restoreRevMutation, {
        id: selectedDocument._id,
        revId: preview.rev.revId,
      });
      // Restoring installs a new CRDT epoch for every field of the revision, so the open handle
      // and the editor bound to it are addressing a superseded generation. Reopen rather than
      // import: importing older bytes into a live document merges, it does not roll back.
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

  const filteredDocuments = useMemo(() => {
    const query = searchQuery.trim().toLowerCase();
    return query
      ? orderedDocuments.filter((document) => document.title.toLowerCase().includes(query))
      : orderedDocuments;
  }, [orderedDocuments, searchQuery]);
  const uploadBusy = uploadNotice?.phase === "saving";

  return (
    <div className="demoShell">
      <DebugOverlay connection={connection} />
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
                  disabled={documentsQuery.query !== "ready" || uploadBusy}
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

            <div className="documentList">
              {bootError ? (
                <div className="documentListEmpty">Documents unavailable — {bootError}</div>
              ) : documentsQuery.query === "loading" ? (
                <div className="documentListEmpty">Loading documents</div>
              ) : documentsQuery.query === "failed" ? (
                <div className="documentListEmpty">Documents unavailable</div>
              ) : (
                filteredDocuments.map((document) => (
                  <DocumentRow
                    key={document._id}
                    active={document._id === selectedDocumentId}
                    document={document}
                    expanded={expandedIds.has(document._id)}
                    pinned={pinnedIds.has(document._id)}
                    onSelect={() => {
                      if (uploadBusy) return;
                      setSelectedDocumentId(document._id);
                      setMobilePane("editor");
                    }}
                    onToggleExpanded={() => void toggleExpanded(document._id)}
                    onTogglePin={() => void togglePin(document._id)}
                  />
                ))
              )}
              {documentsQuery.query === "ready" && filteredDocuments.length === 0 ? (
                <div className="documentListEmpty">
                  {searchQuery ? "No matching documents." : "No documents yet."}
                </div>
              ) : null}
            </div>

            {appError || documentsError ? (
              <div className="sidebarError">{appError ?? errorMessage(documentsError)}</div>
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
                      const next = event.currentTarget.value;
                      setTitleDraft(next);
                      titleFieldRef.current?.queue(next);
                      watchTitleSettle();
                    }}
                    onKeyDown={(event) => {
                      if (event.key === "Escape") {
                        event.currentTarget.blur();
                        return;
                      }
                      if (event.key !== "Enter") return;
                      event.preventDefault();
                      editor.focus();
                    }}
                  />
                </div>
              </div>
              <div className="flex items-center gap-1">
                <RemoteStatus connection={connection} />
                <input
                  ref={uploadInputRef}
                  className="sr-only"
                  type="file"
                  accept={uploadAccept}
                  onChange={(event) => {
                    const file = event.currentTarget.files?.[0];
                    if (file) void insertUploadedFile(file);
                  }}
                />
                <button
                  className="iconButton"
                  type="button"
                  aria-label="Attach a file"
                  disabled={!selectedDocument || uploadBusy}
                  onClick={() => {
                    pendingUploadBlockRef.current = null;
                    const input = uploadInputRef.current;
                    if (input !== null) {
                      input.accept = uploadAccept;
                      input.click();
                    }
                  }}
                  title="Attach a file offline"
                >
                  {uploadNotice?.phase === "saving" ? (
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

            {slashPalette ? (
              <div
                className="commandPalette"
                role="listbox"
                aria-label="Block commands"
                style={{ left: slashPalette.x, top: slashPalette.y }}
              >
                {slashItems.length > 0 ? (
                  slashItems.map((item, index) => (
                    <div className="commandPaletteEntry" key={`${item.group}:${item.title}`}>
                      {index === 0 || slashItems[index - 1]?.group !== item.group ? (
                        <div className="commandPaletteGroup">{item.group}</div>
                      ) : null}
                      <button
                        className="commandPaletteItem"
                        type="button"
                        role="option"
                        aria-selected={index === slashIndex}
                        onMouseDown={(event) => event.preventDefault()}
                        onClick={() => runSlashItem(item)}
                      >
                        <span className="commandPaletteIcon">{item.icon}</span>
                        <span className="commandPaletteCopy">
                          <strong>{item.title}</strong>
                          {item.subtext ? <small>{item.subtext}</small> : null}
                        </span>
                        {item.badge ? <kbd>{item.badge}</kbd> : null}
                      </button>
                    </div>
                  ))
                ) : (
                  <div className="commandPaletteEmpty">No matching commands</div>
                )}
              </div>
            ) : null}

            {uploadNotice ? <UploadStatus notice={uploadNotice} connection={connection} /> : null}

            <div className="documentViewport">
              {binding ? (
                <div
                  aria-busy={bodyPending}
                  className="editor-shell documentEnter"
                  key={bodyKey}
                  onBlur={() => {
                    editorFocusedRef.current = false;
                  }}
                  onFocus={() => {
                    editorFocusedRef.current = true;
                  }}
                >
                  <BlockNoteView
                    editor={editor}
                    data-theming-css-demo
                    emojiPicker={false}
                    filePanel={false}
                    formattingToolbar={false}
                    linkToolbar={false}
                    sideMenu={false}
                    slashMenu={false}
                    tableHandles={false}
                    theme="dark"
                  />
                </div>
              ) : (
                <EmptyDocumentState
                  query={selectedDocumentId === null ? documentsQuery.query : "loading"}
                  onCreate={() => void createDocument()}
                />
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

/**
 * Open one document's structural `body` field and keep the editor bound to the live document.
 *
 * @remarks
 * `onDocument` fires immediately with the current document and again whenever an authoritative
 * refusal rewinds local state onto a fresh Loro session. The replacement carries a new peer, so
 * every binding that captured the old one has to be rebuilt against the new `epoch`.
 */
function useBodyDocument(
  documentId: Id<"documents"> | null,
  reopenNonce: number,
  onError: (message: string) => void,
): {
  binding: BodyBinding | null;
  pending: boolean;
  close: () => Promise<void>;
  flush: () => Promise<void>;
  flushCommits: () => void;
} {
  const [binding, setBinding] = useState<BodyBinding | null>(null);
  const [pending, setPending] = useState(false);
  const handleRef = useRef<BodyHandle | null>(null);
  const commitsRef = useRef<CommitWindow | null>(null);
  const previousDocRef = useRef<LoroDocType | null>(null);
  const generationRef = useRef(0);

  useEffect(() => {
    if (documentId === null) {
      setBinding(null);
      setPending(false);
      return;
    }
    // The outgoing binding stays rendered until the incoming one is ready, so reopening never
    // unmounts the editor for a frame and drops whatever was typed into that frame.
    setPending(true);
    let cancelled = false;
    let opened: BodyHandle | null = null;
    let stopDocument = (): void => undefined;
    let stopStatus = (): void => undefined;
    void openBodyDocument(documentId)
      .then((handle) => {
        if (cancelled) {
          void handle.close().catch(() => undefined);
          return;
        }
        opened = handle;
        handleRef.current = handle;
        let epoch = -1;
        stopDocument = handle.onDocument((doc) => {
          commitsRef.current?.release();
          commitsRef.current = debounceEditorCommits(doc);
          epoch += 1;
          // Only a reopen carries edits forward. A rewind replaces the document precisely because
          // the operations it held were refused, and replaying them would undo that decision.
          const previous = previousDocRef.current;
          if (epoch === 0 && previous !== null && previous !== doc) {
            void carryPendingEdits(previous, doc, documentId).catch((error: unknown) =>
              onError(errorMessage(error)),
            );
          }
          previousDocRef.current = doc;
          generationRef.current += 1;
          (globalThis as unknown as { __demoBody?: unknown }).__demoBody = doc;
          setBinding({ doc, documentId, epoch, generation: generationRef.current });
          setPending(false);
        });
        stopStatus = handle.onStatus((status) => {
          if (status.state !== "error") return;
          const message = status.error.message;
          // A row that has just traded its provisional id for a durable one fails this handle's
          // authorization query before the reopen it triggers can retire the handle. Give the
          // reopen a moment to cancel the report rather than pinning a stale failure on screen.
          window.setTimeout(() => {
            if (!cancelled) onError(message);
          }, 400);
        });
      })
      .catch((error: unknown) => {
        if (cancelled) return;
        setPending(false);
        onError(errorMessage(error));
      });
    return () => {
      cancelled = true;
      stopDocument();
      stopStatus();
      commitsRef.current?.release();
      commitsRef.current = null;
      handleRef.current = null;
      void opened?.close().catch(() => undefined);
    };
  }, [documentId, onError, reopenNonce]);

  const flushCommits = useCallback(() => commitsRef.current?.flush(), []);
  const flush = useCallback(async () => {
    commitsRef.current?.flush();
    await handleRef.current?.flush();
  }, []);
  const close = useCallback(async () => {
    const handle = handleRef.current;
    commitsRef.current?.release();
    commitsRef.current = null;
    handleRef.current = null;
    await handle?.close();
  }, []);

  return { binding, close, flush, flushCommits, pending };
}

function useEmbeddedQuery<T>(
  query: FunctionReference<"query">,
  args: Record<string, unknown>,
  active = true,
): QueryState<T> {
  const [state, setState] = useState<QueryState<T>>({ query: "loading" });
  const argsKey = JSON.stringify(args);

  useEffect(() => {
    if (!active) {
      setState({ query: "loading" });
      return;
    }
    setState({ query: "loading" });
    const watch = client.watchQuery(query, args);
    const read = () => setState(readQuery(() => watch.localQueryResult() as T | undefined));
    const unsubscribe = watch.onUpdate(read);
    read();
    return unsubscribe;
  }, [active, argsKey, query]);

  return state;
}

function usePinnedDocumentIds(): QueryState<Id<"documents">[]> {
  const [state, setState] = useState<QueryState<Id<"documents">[]>>({ query: "loading" });

  useEffect(() => {
    const watch = client.watchQuery(pinnedDocumentsQuery, {});
    const read = () => setState(readQuery(() => watch.localQueryResult()));
    const unsubscribe = watch.onUpdate(read);
    read();
    return unsubscribe;
  }, []);

  return state;
}

function useExpandedDocumentIds(): QueryState<Id<"documents">[]> {
  const [state, setState] = useState<QueryState<Id<"documents">[]>>({ query: "loading" });

  useEffect(() => {
    const watch = client.watchQuery(expandedDocumentsQuery, {});
    const read = () => setState(readQuery(() => watch.localQueryResult()));
    const unsubscribe = watch.onUpdate(read);
    read();
    return unsubscribe;
  }, []);

  return state;
}

function useConnectionState(): EmbeddedConnectionState {
  const [state, setState] = useState<EmbeddedConnectionState>(() => client.connectionState());
  useEffect(() => client.subscribeToConnectionState(setState), []);
  return state;
}

const debugEnabled =
  typeof window !== "undefined" && new URLSearchParams(window.location.search).has("debug");

function DebugOverlay(props: { connection: EmbeddedConnectionState }): ReactElement | null {
  const [lines, setLines] = useState<string[]>(() =>
    (globalThis.__CONVEX_EMBEDDED_DEBUG_EVENTS__ ?? []).slice(-20).map(debugLine),
  );
  useEffect(() => {
    if (!debugEnabled) return;
    const unsubscribeBrowser = subscribeBrowserDebug((event) => {
      setLines((prior) => [...prior.slice(-19), debugLine(event)]);
    });
    return unsubscribeBrowser;
  }, []);
  if (!debugEnabled) return null;
  const { connection } = props;
  return (
    <div
      style={{
        position: "fixed",
        bottom: 0,
        left: 0,
        right: 0,
        zIndex: 9999,
        maxHeight: "45vh",
        overflowY: "auto",
        background: "rgba(0,0,0,0.88)",
        color: "#7fdc7f",
        font: "10px/1.35 monospace",
        padding: "6px 8px",
        whiteSpace: "pre-wrap",
        wordBreak: "break-all",
      }}
    >
      <div style={{ color: "#fff" }}>
        {`local=${connection.local.status} remote=${connection.replication.status} localError=${connection.local.status === "failed" ? connection.local.error.message : "-"} remoteError=${connection.replication.status === "error" || connection.replication.status === "blocked" ? connection.replication.error.message : "-"} ua=${navigator.userAgent.slice(0, 80)}`}
      </div>
      {lines.map((line, index) => (
        <div key={index}>{line}</div>
      ))}
    </div>
  );
}

function debugLine(event: { detail?: unknown; phase: string; source: string }): string {
  const stamp = new Date().toISOString().slice(11, 23);
  const detail = event.detail === undefined ? "" : ` ${JSON.stringify(event.detail).slice(0, 180)}`;
  return `${stamp} [${event.source}] ${event.phase}${detail}`;
}

function UploadStatus(props: {
  connection: EmbeddedConnectionState;
  notice: UploadNotice;
}): ReactElement {
  const { connection, notice } = props;
  const offline =
    connection.replication.status === "offline" || connection.replication.status === "closed";
  const label =
    notice.phase === "saving"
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
      {notice.phase === "saving" || notice.phase === "syncing" ? (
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

function RemoteStatus(props: { connection: EmbeddedConnectionState }): ReactElement | null {
  const { connection } = props;
  const replication = connection.replication;
  if (replication.status === "disabled") return null;
  // `blocked` means the local store never opened, so this is not a sync fault at all. Labelling it
  // "Sync error" sends the reader hunting for a replication bug that is really a local one.
  const failure =
    replication.status === "error" || replication.status === "blocked"
      ? replication.error.message
      : undefined;
  const label =
    replication.status === "online"
      ? replication.sync === "idle"
        ? "Synced"
        : "Online"
      : replication.status === "offline"
        ? "Offline"
        : replication.status === "starting"
          ? "Connecting"
          : replication.status === "closed"
            ? "Offline"
            : replication.status === "blocked"
              ? "Local store failed"
              : "Sync error";
  const icon =
    replication.status === "online" ? (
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

function DocumentRow(props: {
  active: boolean;
  document: DocumentSummary;
  expanded: boolean;
  pinned: boolean;
  onSelect: () => void;
  onToggleExpanded: () => void;
  onTogglePin: () => void;
}): ReactElement {
  return (
    <div className={["documentRow", props.active ? "active" : ""].join(" ")}>
      <button
        className="documentRowSelect"
        type="button"
        onClick={props.onSelect}
        title={props.document.title}
      >
        <FileText className="shrink-0 text-content-tertiary" size={15} />
        <span className="min-w-0 flex-1">
          <span className="block truncate">{props.document.title}</span>
          <span className="block truncate text-xs text-content-tertiary">
            {formatTime(props.document.updatedAt)}
          </span>
          {props.expanded ? (
            <span className="block truncate text-xs text-content-tertiary">
              /{props.document.slug}
            </span>
          ) : null}
        </span>
      </button>
      <button
        className={["documentRowExpand", props.expanded ? "active" : ""].join(" ")}
        type="button"
        aria-label={props.expanded ? "Collapse document details" : "Expand document details"}
        aria-expanded={props.expanded}
        title={props.expanded ? "Hide details on this device" : "Show details on this device"}
        onClick={props.onToggleExpanded}
      >
        {props.expanded ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
      </button>
      <button
        className={["documentRowPin", props.pinned ? "active" : ""].join(" ")}
        type="button"
        aria-label={props.pinned ? "Unpin document" : "Pin document"}
        aria-pressed={props.pinned}
        title={props.pinned ? "Unpin from this device" : "Pin to this device"}
        onClick={props.onTogglePin}
      >
        <Pin size={14} />
      </button>
    </div>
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

/**
 * What a revision actually holds. `title` and `body` are CRDT fields, so a revision keeps their
 * restorable bytes under a digest instead of a value any query could hand back — there is no
 * document to render here, only the fields a restore would reinstate.
 */
function SnapshotFields(props: {
  document: DocumentSummary | null;
  preview: HistoryPreview | null;
}): ReactElement {
  const { document, preview } = props;
  const rows: Array<{ label: string; value: string }> = preview
    ? [
        { label: "slug", value: preview.slug || "—" },
        { label: "updatedAt", value: formatTime(preview.updatedAt) },
      ]
    : document
      ? [
          { label: "title", value: document.title || "—" },
          { label: "slug", value: document.slug || "—" },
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
          {preview.crdt.length === 0 ? (
            <p className="text-[0.95rem] leading-7 text-content-secondary">
              This revision captured no collaborative field state.
            </p>
          ) : (
            <dl className="grid grid-cols-[8rem_1fr] gap-y-2 text-[0.95rem] leading-7">
              {preview.crdt.map((field) => (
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

function revisionFromWire(revision: RevisionWire): EmbeddedRev {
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

function previewFromRevision(revision: RevisionWire, fallback?: EmbeddedRev): HistoryPreview {
  const rev = fallback ?? revisionFromWire(revision);
  const value = revision.value ?? {};
  return {
    createdAt: fallback?.updatedTime ?? rev.updatedTime,
    crdt: revision.crdt ?? [],
    rev,
    slug: typeof value.slug === "string" ? value.slug : "",
    updatedAt: typeof value.updatedAt === "number" ? value.updatedAt : rev.updatedTime,
  };
}

function blockText(block: PartialBlock | Block): string {
  const content = "content" in block ? block.content : undefined;
  if (typeof content === "string") return content;
  if (!Array.isArray(content)) return "";
  return content
    .map((item) => {
      if (typeof item === "string") return item;
      if (item && typeof item === "object" && "text" in item) {
        const text = (item as { text?: unknown }).text;
        return typeof text === "string" ? text : "";
      }
      return "";
    })
    .join("");
}

function slashQueryFromEditor(editor: {
  getTextCursorPosition(): { block: Block };
}): string | null {
  try {
    const text = blockText(editor.getTextCursorPosition().block);
    const match = /^\/([^\n]*)$/.exec(text);
    return match?.[1] ?? null;
  } catch {
    return null;
  }
}

function formatTime(value: number): string {
  return new Intl.DateTimeFormat(undefined, {
    day: "numeric",
    hour: "numeric",
    minute: "2-digit",
    month: "short",
  }).format(value);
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
