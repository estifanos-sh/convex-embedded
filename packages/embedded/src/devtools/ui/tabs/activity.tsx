/// <reference lib="dom" />

import { createEffect, createMemo, createSignal, For, Show } from "solid-js";
import { render } from "solid-js/web";

import type { DevtoolsSource } from "../../core/source";

import type { AttributeValue, Span } from "../../../runtime/trace";
import { statusBadge } from "../components";
import { time } from "../dom";
import { jsonViewer } from "../json";
import { accessor } from "../solid";
import type { Tab } from "../tab";

const kinds = ["all", "query", "mutation", "action", "upload", "other"];

export class ActivityTab implements Tab {
  readonly id = "activity";
  readonly label = "Activity";
  private stop: (() => void) | undefined;

  constructor(private readonly source: DevtoolsSource) {}

  open(host: HTMLElement): void {
    this.stop = render(() => this.view(), host);
  }

  close(): void {
    this.stop?.();
    this.stop = undefined;
  }

  private view() {
    const { source } = this;
    const snapshot = accessor(source.views.activity);
    const [filter, setFilter] = createSignal("");
    const [kind, setKind] = createSignal("all");
    const [selectedId, setSelectedId] = createSignal<string | null>(null);
    const spans = createMemo(() => snapshot().activity);
    const roots = createMemo(() => {
      const retained = new Set(spans().map((span) => span.id));
      return spans()
        .filter((span) => span.parent === undefined || !retained.has(span.parent))
        .filter((span) => span.name !== "remote.tick" && span.name !== "store.commit")
        .sort((a, b) => b.start - a.start)
        .filter((span) => {
          if (kind() !== "all" && category(span) !== kind()) return false;
          return `${span.name} ${text(span.attributes.function)} ${text(span.attributes.args)}`
            .toLowerCase()
            .includes(filter().toLowerCase());
        });
    });
    const selected = createMemo(() => roots().find((span) => span.id === selectedId()));
    const children = createMemo(() => {
      const id = selected()?.id;
      return id === undefined ? [] : spans().filter((span) => span.parent === id);
    });

    createEffect(() => {
      if (!roots().some((span) => span.id === selectedId())) {
        setSelectedId(roots()[0]?.id ?? null);
      }
    });

    return (
      <section class="ce-page">
        <div class="ce-toolbar">
          <input
            class="ce-input"
            value={filter()}
            placeholder="Filter spans"
            onInput={(event) => setFilter(event.currentTarget.value)}
          />
          <div class="ce-segmented">
            <For each={kinds}>
              {(item) => (
                <button
                  class="ce-segment"
                  data-active={item === kind()}
                  type="button"
                  onClick={() => {
                    setKind(item);
                    setSelectedId(null);
                  }}
                >
                  {item}
                </button>
              )}
            </For>
          </div>
          <div class="ce-toolbar-spacer" />
          <button
            class="ce-button"
            type="button"
            onClick={() => {
              setSelectedId(null);
              source.clear();
            }}
          >
            Clear
          </button>
        </div>
        <div class="ce-page-body">
          <div class="ce-admin-grid" data-detail={Boolean(selected())}>
            <main class="ce-admin-main">
              <Show
                when={roots().length > 0}
                fallback={<div class="ce-empty-state">No activity yet.</div>}
              >
                <SpanTable spans={roots()} selectedId={selectedId()} onSelect={setSelectedId} />
              </Show>
            </main>
            <Show when={selected()}>
              {(span) => (
                <aside class="ce-admin-detail">
                  <SpanDetail span={span()} children={children()} />
                </aside>
              )}
            </Show>
          </div>
        </div>
      </section>
    );
  }
}

/** `client.<kind>` spans are the application's calls; everything else is runtime work. */
function category(span: Span): string {
  return span.name.startsWith("client.") ? span.name.slice("client.".length) : "other";
}

function status(span: Span): "pending" | "success" | "error" {
  if (span.error !== undefined) return "error";
  return span.end === undefined ? "pending" : "success";
}

function duration(span: Span): string {
  return span.end === undefined ? "" : formatMs(span.end - span.start);
}

function text(value: unknown): string {
  return typeof value === "string" ? value : "";
}

function cell(name: string, value: AttributeValue | undefined): string {
  if (typeof value === "number" && name.endsWith("_ms")) return formatMs(value);
  if (typeof value === "object") return value.join(", ");
  return value === undefined ? "" : String(value);
}

function SpanTable(props: {
  onSelect: (id: string) => void;
  spans: readonly Span[];
  selectedId: string | null;
}) {
  return (
    <table class="ce-table ce-data-table">
      <thead>
        <tr>
          <For each={["Status", "Span", "Function", "Duration", "Started"]}>
            {(heading) => <th>{heading}</th>}
          </For>
        </tr>
      </thead>
      <tbody>
        <For each={props.spans}>
          {(span) => (
            <tr
              class="ce-row"
              data-active={span.id === props.selectedId}
              onClick={() => props.onSelect(span.id)}
            >
              <td>{statusBadge(status(span))}</td>
              <td>{span.name}</td>
              <td>{text(span.attributes.function)}</td>
              <td>{duration(span)}</td>
              <td>{time(span.start)}</td>
            </tr>
          )}
        </For>
      </tbody>
    </table>
  );
}

function SpanDetail(props: { children: readonly Span[]; span: Span }) {
  const span = () => props.span;
  return (
    <div>
      <div class="ce-detail-head">
        <span>{span().name}</span>
        <code>{text(span().attributes.function) || span().id}</code>
        {statusBadge(status(span()))}
      </div>
      <div class="ce-section ce-kv">
        <span>Started</span>
        <span>{time(span().start)}</span>
        <span>Duration</span>
        <span>{duration(span())}</span>
        <For each={Object.entries(span().attributes)}>
          {([name, value]) => (
            <>
              <span>{name}</span>
              <span>{cell(name, value)}</span>
            </>
          )}
        </For>
      </div>
      <Show when={span().error}>
        {(error) => (
          <div class="ce-section">
            <h3>Error</h3>
            <pre class="ce-error">{error()}</pre>
          </div>
        )}
      </Show>
      <Show when={span().events.length > 0}>
        <div class="ce-section">
          <h3>Events</h3>
          {jsonViewer(span().events)}
        </div>
      </Show>
      <Show when={props.children.length > 0}>
        <div class="ce-section">
          <h3>Nested spans</h3>
          <For each={props.children}>
            {(child) => (
              <div class="ce-kv">
                <span>{child.name}</span>
                <span>{duration(child)}</span>
                <For each={Object.entries(child.attributes)}>
                  {([name, value]) => (
                    <>
                      <span>{name}</span>
                      <span>{cell(name, value)}</span>
                    </>
                  )}
                </For>
              </div>
            )}
          </For>
        </div>
      </Show>
    </div>
  );
}

function formatMs(value: number): string {
  if (value < 1) return `${value.toFixed(2)}ms`;
  if (value < 10) return `${value.toFixed(1)}ms`;
  return `${Math.trunc(value)}ms`;
}
