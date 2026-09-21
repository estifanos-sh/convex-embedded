/// <reference lib="dom" />

import { runtimeFailureRecovery } from "../../core/runtime-failure";
import type { DevtoolsSource } from "../../core/source";
import type {
  EmbeddedDevtoolsSchemaTable,
  EmbeddedDevtoolsSnapshot,
  EmbeddedDevtoolsTable,
} from "../../core/types";
import { copyButton, rowId, valuePreview } from "../components";
import { button, el, empty, setStatus } from "../dom";
import { JsonEditor, jsonViewer, parseObject, stringify } from "../json";
import { Split } from "../split";
import type { Tab } from "../tab";

const PAGE_SIZE = 50;
const CELL_MAX = 80;

interface Rows {
  cursor: string | null;
  done: boolean;
  editError: string;
  editing: boolean;
  loadedTable: string | null;
  pendingRefresh: boolean;
  rows: Record<string, unknown>[];
  rowsError: string | null;
  rowsStatus: "error" | "idle" | "loading" | "ready";
  schemaExpanded: boolean;
  selectedRowId: string | null;
  table: string | null;
}

function idle(table: string | null): Rows {
  return {
    cursor: null,
    done: true,
    editError: "",
    editing: false,
    loadedTable: null,
    pendingRefresh: false,
    rows: [],
    rowsError: null,
    rowsStatus: "idle",
    schemaExpanded: false,
    selectedRowId: null,
    table,
  };
}

export class DataTab implements Tab {
  readonly id = "data";
  readonly label = "Data";
  private state = idle(null);
  private editor: JsonEditor | undefined;
  private listOpen = false;
  private narrow = false;
  private resetPending = false;
  private stops: Array<() => void> = [];
  private readonly list = el("aside", { className: "ce-data-list" });
  private readonly main = el("main", { className: "ce-data-main" });
  private readonly detail = el("aside", { className: "ce-data-detail" });
  private readonly listSplit = new Split({
    key: "convex-embedded-devtools-data-list-width",
    label: "Resize table list",
    fallback: 240,
    min: 160,
    max: 420,
  });
  private readonly detailSplit = new Split({
    key: "convex-embedded-devtools-data-detail-width",
    label: "Resize document detail",
    fallback: 460,
    min: 320,
    max: 780,
    invert: true,
  });
  private readonly root = el(
    "div",
    { className: "ce-data" },
    this.list,
    this.listSplit.handle,
    this.main,
    this.detailSplit.handle,
    this.detail,
  );
  private readonly sentinels = new IntersectionObserver(
    (entries) => {
      const { state } = this;
      if (
        entries.some((entry) => entry.isIntersecting) &&
        state.table &&
        !state.done &&
        state.rowsStatus !== "loading"
      ) {
        void this.loadRows(false);
      }
    },
    { root: this.main, rootMargin: "220px" },
  );
  private readonly resizes = new ResizeObserver(() => this.layout());

  constructor(private readonly source: DevtoolsSource) {}

  open(host: HTMLElement): void {
    host.replaceChildren(this.root);
    this.resizes.observe(this.root);
    this.stops = [
      this.listSplit.width.subscribe(() => this.layout()),
      this.detailSplit.width.subscribe(() => this.layout()),
      this.source.views.data.subscribe(() => {
        this.renderList();
        const { state } = this;
        if (!state.table) return;
        if (state.rowsStatus === "loading" || state.editing) {
          state.pendingRefresh = true;
          return;
        }
        void this.loadRows(true, state.selectedRowId ?? undefined);
      }),
    ];
    this.renderList();
    void this.loadRows(true);
  }

  close(): void {
    this.editor?.close();
    this.editor = undefined;
    this.resizes.disconnect();
    this.sentinels.disconnect();
    for (const stop of this.stops) stop();
    this.stops = [];
  }

  private get snapshot(): EmbeddedDevtoolsSnapshot {
    return this.source.views.data.get();
  }

  private runtimeErrorState(error: string | null, compact = false): HTMLElement {
    const recovery = runtimeFailureRecovery(error);
    return errorState(
      recovery.title,
      recovery.summary,
      error,
      recovery.retry ? () => void this.refreshRuntimeRows() : undefined,
      recovery.reset && this.source.resettable
        ? () => void this.resetFailedLocalStore()
        : undefined,
      this.resetPending,
      compact,
    );
  }

  private renderList(): void {
    const { snapshot } = this;
    const tables = snapshot.data.filter((table) => !table.system);
    this.reconcileSelectedTable(tables);
    const items: Array<HTMLElement | string> = [
      ...(this.narrow && this.listOpen
        ? [
            button("Back to table", () => {
              this.listOpen = false;
              this.layout();
            }),
          ]
        : []),
      el("div", { className: "ce-label", text: "Tables" }),
      ...tables.map((table) => this.tableButton(table)),
    ];
    this.list.replaceChildren(...items);
    if (tables.length) return;
    if (snapshot.runtime.status === "pending") {
      this.list.append(empty("Loading tables..."));
      return;
    }
    if (snapshot.runtime.status === "error") {
      this.list.append(this.runtimeErrorState(snapshot.runtime.error, true));
      return;
    }
    this.list.append(empty("No tables."));
  }

  private tableButton(table: EmbeddedDevtoolsTable): HTMLElement {
    return el(
      "button",
      {
        className: "ce-item",
        dataset: { active: table.name === this.state.table },
        on: {
          click: () => {
            this.selectTable(table.name);
            this.renderList();
            this.layout();
            void this.loadRows(true);
          },
        },
      },
      el("span", { text: table.name }),
      el("small", { text: String(table.rowCount) }),
    );
  }

  private renderMain(): void {
    const { main, snapshot, state } = this;
    this.sentinels.disconnect();
    main.replaceChildren();
    if (!state.table) {
      if (snapshot.runtime.status === "pending") {
        main.append(empty("Loading tables..."));
      } else if (snapshot.runtime.status === "error") {
        main.append(this.runtimeErrorState(snapshot.runtime.error));
      } else {
        main.append(empty("No tables."));
      }
      return;
    }
    const meta = snapshot.data.find((table) => table.name === state.table);
    main.append(
      el(
        "div",
        { className: "ce-data-head" },
        button(
          "Tables",
          () => {
            this.listOpen = true;
            this.layout();
          },
          "ce-data-browse",
        ),
        el("strong", { text: state.table }),
        el("span", { text: `${meta?.rowCount ?? 0} rows` }),
        el("span", { text: `${state.rows.length} loaded` }),
        state.rowsStatus === "loading" ? el("span", { text: "loading" }) : null,
        snapshot.runtime.status === "ready"
          ? button("Clear local data", () => void this.clearLocalData(), "ce-button-danger")
          : null,
      ),
    );
    if (snapshot.runtime.status === "error") {
      main.append(this.runtimeErrorState(snapshot.runtime.error));
      if (!state.rows.length && state.loadedTable !== state.table) return;
    }
    const schema = snapshot.schema.find((entry) => entry.name === state.table);
    const schemaNode = this.schemaBlock(schema);
    if (schemaNode) main.append(schemaNode);
    if (state.rowsError) {
      main.append(
        errorState(
          "Rows unavailable",
          "The selected table could not be read.",
          state.rowsError,
          () => void this.loadRows(true, state.selectedRowId ?? undefined),
          undefined,
          this.resetPending,
        ),
      );
      return;
    }
    if (!state.rows.length) {
      main.append(
        state.rowsStatus === "loading" || state.loadedTable !== state.table
          ? empty("Loading rows...")
          : empty("No rows."),
      );
      return;
    }
    const fields = columns(state.rows);
    main.append(
      el(
        "table",
        { className: "ce-table ce-data-table" },
        el("thead", {}, el("tr", {}, ...fields.map((column) => el("th", { text: column })))),
        el(
          "tbody",
          {},
          ...state.rows.map((row) => {
            const id = rowId(row);
            return el(
              "tr",
              {
                className: "ce-row",
                dataset: { active: id === state.selectedRowId },
                on: {
                  click: () => {
                    state.selectedRowId = id;
                    state.editing = false;
                    state.editError = "";
                    this.renderMain();
                    this.renderDetail();
                  },
                },
              },
              ...fields.map((column) => el("td", {}, cell(row[column]))),
            );
          }),
        ),
      ),
    );
    if (!state.done) {
      const sentinel = el("div", { className: "ce-sentinel" });
      main.append(sentinel);
      this.sentinels.observe(sentinel);
    }
  }

  private renderDetail(): void {
    const { detail, state } = this;
    this.editor?.close();
    this.editor = undefined;
    const row = state.selectedRowId
      ? state.rows.find((entry) => rowId(entry) === state.selectedRowId)
      : undefined;
    if (!row) {
      detail.replaceChildren();
      detail.dataset.open = "false";
      this.layout();
      return;
    }
    detail.dataset.open = "true";
    const editable = state.table !== null;
    const status = el("span", { className: "ce-status" });
    detail.replaceChildren(
      el(
        "div",
        { className: "ce-detail-head" },
        el("span", { text: "Document" }),
        el("code", { text: state.selectedRowId ?? "" }),
        el(
          "div",
          {},
          editable && !state.editing
            ? button("Edit", () => {
                state.editing = true;
                this.renderDetail();
              })
            : null,
          state.selectedRowId ? copyButton("Copy ID", state.selectedRowId) : null,
          button("Close", () => {
            state.selectedRowId = null;
            state.editing = false;
            this.renderMain();
            this.renderDetail();
          }),
        ),
      ),
      state.editing && editable
        ? this.editorBlock(row, status)
        : el("div", { className: "ce-section" }, jsonViewer(row)),
      status,
    );
    this.layout();
  }

  private editorBlock(row: Record<string, unknown>, status: HTMLElement): HTMLElement {
    const { state } = this;
    const fields = Object.fromEntries(
      Object.entries(row).filter(([key]) => key !== "_id" && key !== "_creationTime"),
    );
    const editor = new JsonEditor({ minHeight: 260, value: stringify(fields) });
    this.editor = editor;
    return el(
      "div",
      { className: "ce-section" },
      editor.element,
      el(
        "div",
        { className: "ce-actions" },
        button("Save", () => {
          void this.save(rowId(row), editor.value, status);
        }),
        button("Cancel", () => {
          state.editing = false;
          state.editError = "";
          if (state.pendingRefresh) {
            state.pendingRefresh = false;
            void this.loadRows(true, state.selectedRowId ?? undefined);
            return;
          }
          this.renderDetail();
        }),
        button(
          "Delete",
          () => {
            void this.remove(rowId(row), status);
          },
          "ce-button-danger",
        ),
      ),
      state.editError ? el("div", { className: "ce-error", text: state.editError }) : null,
    );
  }

  private async clearLocalData(): Promise<void> {
    if (
      !globalThis.confirm(
        "Clear all local embedded data for this browser origin? This removes OPFS-backed local rows and cannot be undone.",
      )
    ) {
      return;
    }
    this.state = { ...idle(null), schemaExpanded: this.state.schemaExpanded };
    await this.source.clearLocalData();
    this.renderList();
    this.renderMain();
    this.renderDetail();
  }

  private async resetFailedLocalStore(): Promise<void> {
    if (this.resetPending) return;
    if (
      !globalThis.confirm(
        "Delete this browser's local embedded store and reopen it fresh? Hosted Convex data is retained.",
      )
    )
      return;
    this.resetPending = true;
    this.renderList();
    this.renderMain();
    try {
      await this.source.resetFailedLocalStore();
    } catch {
    } finally {
      this.resetPending = false;
      this.renderList();
      this.renderMain();
      this.renderDetail();
    }
  }

  private async save(id: string, raw: string, status: HTMLElement): Promise<void> {
    const { state } = this;
    if (!state.table) return;
    try {
      await this.source.patchDocument(state.table, id, parseObject(raw));
      state.editing = false;
      state.editError = "";
      await this.loadRows(true, id);
      setStatus(status, "Saved", "success");
    } catch (error) {
      state.editError = error instanceof Error ? error.message : String(error);
      this.renderDetail();
    }
  }

  private async remove(id: string, status: HTMLElement): Promise<void> {
    const { state } = this;
    if (!state.table) return;
    if (!confirm(`Delete ${id} from ${state.table}?`)) return;
    try {
      await this.source.deleteDocument(state.table, id);
      state.selectedRowId = null;
      state.editing = false;
      await this.loadRows(true);
      setStatus(status, "Deleted", "success");
    } catch (error) {
      setStatus(status, error instanceof Error ? error.message : String(error), "error");
    }
  }

  private schemaBlock(schema: EmbeddedDevtoolsSchemaTable | undefined): HTMLElement | null {
    if (!schema?.indexes.length) return null;
    return el(
      "div",
      { className: "ce-schema" },
      el(
        "button",
        {
          className: "ce-schema-toggle",
          on: {
            click: () => {
              this.state.schemaExpanded = !this.state.schemaExpanded;
              this.renderMain();
            },
          },
        },
        caret(this.state.schemaExpanded),
        el("span", { text: `Indexes (${schema.indexes.length})` }),
      ),
      this.state.schemaExpanded
        ? el(
            "div",
            { className: "ce-indexes" },
            ...schema.indexes.map((index) =>
              el(
                "div",
                {},
                el("code", { text: index.name }),
                el("span", { text: index.fields.join(", ") }),
              ),
            ),
          )
        : null,
    );
  }

  private async loadRows(reset: boolean, keepId?: string): Promise<void> {
    const { state } = this;
    if (!state.table || state.rowsStatus === "loading") return;
    const table = state.table;
    if (reset) {
      if (state.loadedTable !== table) state.rows = [];
      state.loadedTable = null;
      state.cursor = null;
      state.done = true;
      state.selectedRowId = keepId ?? null;
    }
    state.pendingRefresh = false;
    state.rowsError = null;
    state.rowsStatus = "loading";
    this.renderMain();
    try {
      const page = await this.source.listTableRows(table, {
        cursor: state.cursor,
        limit: PAGE_SIZE,
      });
      if (this.state !== state || state.table !== table) return;
      state.rows = (reset ? page.rows : state.rows.concat(page.rows)).sort(compareRows);
      state.loadedTable = table;
      state.cursor = page.cursor;
      state.done = page.isDone;
      state.rowsStatus = "ready";
    } catch (error) {
      if (this.state === state && state.table === table) {
        state.rowsError = formatError(error);
        state.loadedTable = table;
        state.done = true;
        state.rowsStatus = "error";
      }
    } finally {
      if (this.state === state && state.table === table) {
        this.renderMain();
        this.renderDetail();
        if (state.pendingRefresh && !state.editing) {
          void this.loadRows(true, state.selectedRowId ?? undefined);
        }
      }
    }
  }

  private layout(): void {
    const { root, detail, listSplit, detailSplit } = this;
    if (!root.clientWidth) return;
    const hasDetail = detail.dataset.open === "true";
    this.narrow = root.clientWidth < 760;
    root.dataset.narrow = String(this.narrow);
    root.dataset.listOpen = String(this.listOpen);
    if (this.narrow) {
      listSplit.handle.style.display = "none";
      detailSplit.handle.style.display = "none";
      detail.style.display = hasDetail ? "" : "none";
      root.style.gridTemplateColumns = "minmax(0,1fr)";
      return;
    }
    this.listOpen = false;
    const listWidth = listSplit.fit(root.clientWidth - 420);
    const detailWidth = detailSplit.fit(root.clientWidth - listWidth - 240);
    detailSplit.handle.style.display = hasDetail ? "" : "none";
    detail.style.display = hasDetail ? "" : "none";
    root.style.gridTemplateColumns = hasDetail
      ? `${listWidth}px 7px minmax(0,1fr) 7px ${detailWidth}px`
      : `${listWidth}px 7px minmax(0,1fr)`;
  }

  private selectTable(table: string | null): void {
    if (this.state.table === table) return;
    this.state = idle(table);
    this.listOpen = false;
  }

  private reconcileSelectedTable(tables: EmbeddedDevtoolsTable[]): void {
    if (this.state.table && tables.some((table) => table.name === this.state.table)) return;
    this.selectTable(tables[0]?.name ?? null);
  }

  private async refreshRuntimeRows(): Promise<void> {
    const table = this.state.table;
    await this.source.refresh();
    this.renderList();
    if (table) await this.loadRows(true, this.state.selectedRowId ?? undefined);
  }
}

function caret(open: boolean): HTMLElement {
  return el("span", { className: "ce-caret", text: open ? "v" : ">" });
}

function columns(rows: Record<string, unknown>[]): string[] {
  const set = new Set<string>();
  for (const row of rows) for (const key of Object.keys(row)) set.add(key);
  const rank = (key: string) => (key === "_id" ? 0 : key === "_creationTime" ? 1 : 2);
  return [...set].sort((left, right) => rank(left) - rank(right) || left.localeCompare(right));
}

function cell(value: unknown): HTMLElement {
  const preview = truncate(valuePreview(value));
  return el("span", {
    className: value === null || value === undefined ? "ce-cell-dim" : "ce-cell",
    text: preview,
  });
}

function truncate(value: string): string {
  return value.length > CELL_MAX ? `${value.slice(0, CELL_MAX)}...` : value;
}

function compareRows(left: Record<string, unknown>, right: Record<string, unknown>): number {
  const leftTime = numeric(left._creationTime);
  const rightTime = numeric(right._creationTime);
  return leftTime - rightTime || rowId(left).localeCompare(rowId(right));
}

function numeric(value: unknown): number {
  return typeof value === "number" && Number.isFinite(value) ? value : 0;
}

function errorState(
  title: string,
  summary: string,
  message: string | null,
  retry?: () => void,
  reset?: () => void,
  resetPending = false,
  compact = false,
): HTMLElement {
  return el(
    "div",
    { className: `ce-state ce-state-error${compact ? " ce-state-compact" : ""}` },
    el("strong", { className: "ce-state-title", text: title }),
    compact ? null : el("span", { className: "ce-state-summary", text: summary }),
    compact || !message
      ? null
      : el(
          "details",
          { className: "ce-state-details" },
          el("summary", { text: "Show error details" }),
          el("pre", { className: "ce-state-detail", text: message }),
        ),
    retry || reset
      ? el(
          "div",
          { className: "ce-state-actions" },
          retry ? button("Retry", retry, "", resetPending) : null,
          reset
            ? button(
                resetPending ? "Reopening local store…" : "Delete local store and reopen",
                reset,
                "ce-button-danger",
                resetPending,
              )
            : null,
        )
      : null,
  );
}

function formatError(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}
