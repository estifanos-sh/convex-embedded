/// <reference lib="dom" />

import { createEffect, createMemo, createSignal, For, Show } from "solid-js";

import { crdtTailCell, crdtTailDepth } from "../../core/crdt";
import type {
  EmbeddedDevtoolsCrdtField,
  EmbeddedDevtoolsCrdtFold,
  EmbeddedDevtoolsSource,
} from "../../core/types";
import { copyButton } from "../components";
import { badge, size, time } from "../dom";
import { jsonViewer } from "../json";
import { createViewSnapshot } from "../signal";

function key(field: EmbeddedDevtoolsCrdtField): string {
  return `${field.table}|${field.rowId}|${field.field}`;
}

function countText(field: EmbeddedDevtoolsCrdtField, value: number): string {
  return field.effectRead.status === "unavailable" ? "?" : String(value);
}

function hasCounts(field: EmbeddedDevtoolsCrdtField): boolean {
  return field.effectRead.status !== "unavailable";
}

export function CrdtTab(props: { source: EmbeddedDevtoolsSource }) {
  const snapshot = createViewSnapshot(props.source, "crdt");
  const [selected, setSelected] = createSignal("");
  const crdt = createMemo(() => snapshot().crdt);
  const fields = createMemo(() => crdt().fields);
  const field = createMemo(() => fields().find((entry) => key(entry) === selected()));
  const folds = createMemo(() => {
    const active = field();
    if (!active) return crdt().folds;
    return crdt().folds.filter(
      (fold) =>
        fold.table === active.table && fold.rowId === active.rowId && fold.field === active.field,
    );
  });

  createEffect(() => {
    if (!fields().some((entry) => key(entry) === selected())) {
      setSelected(fields()[0] === undefined ? "" : key(fields()[0]!));
    }
  });

  return (
    <section class="ce-page">
      <div class="ce-toolbar">
        <h3>Collaborative fields</h3>
        <span class="ce-status">{fields().length}</span>
        <div class="ce-toolbar-spacer" />
        <button class="ce-button" type="button" onClick={() => void props.source.refresh()}>
          Refresh
        </button>
      </div>
      <div class="ce-page-body">
        <div class="ce-admin-grid" data-detail={Boolean(field())}>
          <main class="ce-admin-main">
            <Show
              when={fields().length > 0}
              fallback={
                <div class="ce-empty-state">
                  No collaborative fields on this device. A CRDT field appears once a replicated row
                  carrying one exists locally.
                </div>
              }
            >
              <CrdtTable fields={fields()} selected={selected()} onSelect={setSelected} />
            </Show>
            <FoldTimeline folds={folds()} />
          </main>
          <Show when={field()}>
            {(entry) => (
              <aside class="ce-admin-detail">
                <CrdtDetail field={entry()} unavailable={crdt().unavailable} />
              </aside>
            )}
          </Show>
        </div>
      </div>
    </section>
  );
}

function CrdtTable(props: {
  fields: readonly EmbeddedDevtoolsCrdtField[];
  onSelect: (id: string) => void;
  selected: string;
}) {
  return (
    <table class="ce-table ce-data-table">
      <thead>
        <tr>
          <For
            each={[
              "Table",
              "Row",
              "Field",
              "Kind",
              "Epoch",
              "Checkpoint through",
              "Tail",
              "Pending",
              "Rejected",
            ]}
          >
            {(heading) => <th>{heading}</th>}
          </For>
        </tr>
      </thead>
      <tbody>
        <For each={props.fields}>
          {(field) => (
            <tr
              class="ce-row"
              data-active={key(field) === props.selected}
              onClick={() => props.onSelect(key(field))}
            >
              <td>{field.table}</td>
              <td>{field.rowId}</td>
              <td>{field.field}</td>
              <td>{badge(field.kind)}</td>
              <td>{field.epoch}</td>
              <td class={field.checkpoint ? "" : "ce-cell-dim"}>
                {field.checkpoint?.throughCursor ?? (field.checkpoint ? "(origin)" : "none")}
              </td>
              <td class={hasCounts(field) && field.tail > 0 ? "ce-cell-warn" : "ce-cell-dim"}>
                {crdtTailCell(field)}
              </td>
              <td class={hasCounts(field) && field.pending > 0 ? "ce-cell-warn" : "ce-cell-dim"}>
                {countText(field, field.pending)}
              </td>
              <td class={hasCounts(field) && field.rejected > 0 ? "ce-cell-alarm" : "ce-cell-dim"}>
                {countText(field, field.rejected)}
              </td>
            </tr>
          )}
        </For>
      </tbody>
    </table>
  );
}

function FoldTimeline(props: { folds: readonly EmbeddedDevtoolsCrdtFold[] }) {
  return (
    <div class="ce-section">
      <h3>Checkpoint folds</h3>
      <Show
        when={props.folds.length > 0}
        fallback={
          <div class="ce-empty">
            No fold observed in this window. A push folds when its tail has grown enough to pay for
            the rewrite; the checkpoint cursor advances and the tail resets in the same step.
          </div>
        }
      >
        <table class="ce-table ce-data-table">
          <thead>
            <tr>
              <For each={["At", "Field", "Epoch", "Tail absorbed", "From cursor", "To cursor"]}>
                {(heading) => <th>{heading}</th>}
              </For>
            </tr>
          </thead>
          <tbody>
            <For each={props.folds}>
              {(fold) => (
                <tr>
                  <td>{time(fold.at)}</td>
                  <td>{`${fold.table}.${fold.field}`}</td>
                  <td>{fold.epoch}</td>
                  <td>{fold.tailBefore ?? ""}</td>
                  <td class="ce-cell-dim">{fold.fromCursor ?? "(origin)"}</td>
                  <td>{fold.toCursor ?? ""}</td>
                </tr>
              )}
            </For>
          </tbody>
        </table>
      </Show>
    </div>
  );
}

function CrdtDetail(props: { field: EmbeddedDevtoolsCrdtField; unavailable: readonly string[] }) {
  return (
    <div>
      <div class="ce-detail-head">
        <span>{props.field.kind}</span>
        <code>{`${props.field.table}.${props.field.field}`}</code>
        <div>{copyButton("Copy row id", props.field.rowId)}</div>
      </div>
      <div class="ce-section">
        <div class="ce-kv">
          <span>row</span>
          <span>{props.field.rowId}</span>
          <span>epoch</span>
          <span>{props.field.epoch}</span>
          <span>version</span>
          <span>{props.field.version}</span>
          <span>accepted cursor</span>
          <span>{props.field.acceptedCursor ?? "none"}</span>
          <span>checkpoint hash</span>
          <span>{props.field.checkpoint?.hash ?? "none"}</span>
          <span>through cursor</span>
          <span>{props.field.checkpoint?.throughCursor ?? "(origin)"}</span>
          <span>checkpoint bytes</span>
          <span>{size(props.field.checkpoint?.bytes)}</span>
          <span>checkpoint written</span>
          <span>{time(props.field.checkpoint?.createdTime)}</span>
          <span>tail depth</span>
          <span>{crdtTailDepth(props.field)}</span>
          <span>tail bytes</span>
          <span>
            {props.field.effectRead.status === "unavailable" ? "?" : size(props.field.tailBytes)}
          </span>
          <span>pending local</span>
          <span>{countText(props.field, props.field.pending)}</span>
          <span>rejected</span>
          <span>{countText(props.field, props.field.rejected)}</span>
        </div>
      </div>
      <div class="ce-section">
        <h4>Not available on this device</h4>
        <ul class="ce-notes">
          <For each={props.unavailable}>{(note) => <li>{note}</li>}</For>
        </ul>
      </div>
      <div class="ce-section">{jsonViewer(props.field)}</div>
    </div>
  );
}
