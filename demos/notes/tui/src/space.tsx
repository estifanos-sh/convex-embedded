import type { KeyEvent } from "@opentui/core";
import { useKeyboard } from "@opentui/react";
import { usePaginatedQuery, useQuery } from "convex/react";
import { useEffect, useState, type ReactNode } from "react";

import { api } from "../../convex/_generated/api.ts";
import type { Id } from "../../convex/_generated/dataModel.ts";
import { title, type Space } from "../../lib/workspace.ts";
import { client } from "./lib/client.ts";
import { Note } from "./note.tsx";
import { Boundary, Quiet, Row, tone } from "./ui.tsx";

/** Which pane the keys drive. */
export type Focus = "spaces" | "pages" | "note";

const PAGES = 64;

/**
 * The open space: its pages, the last edited first, and the selected one open beside them. It
 * takes the keys while its pages or its note have focus; a page this device just made is
 * followed to its hosted id once its insert settles (docs/spec/storage/ids.md, Settled).
 */
export function SpaceView(props: {
  space: Space;
  focus: Focus;
  onFocus: (focus: Focus) => void;
  report: (error: unknown) => void;
  pagesWidth: number;
}): ReactNode {
  const { space, onFocus, report } = props;
  const id = space.space._id;
  const editable = space.member.role !== "viewer";
  const pages = usePaginatedQuery(api.pages.list, { space: id }, { initialNumItems: PAGES });
  const { status, loadMore } = pages;
  useEffect(() => {
    if (status === "CanLoadMore") loadMore(PAGES);
  }, [status, loadMore]);
  const [pageId, setPageId] = useState<Id<"pages"> | null>(null);
  const rows = pages.results;
  const chosen = rows.find((row) => row._id === pageId);
  const page = pageId === null ? rows[0] : chosen;
  // The note pane holds the keys only while a page is open in it.
  const focus: Focus = props.focus === "note" && page === undefined ? "pages" : props.focus;

  const write = (): void => {
    if (!editable) return;
    client
      .mutation(api.pages.create, {
        space: id,
        parent: null,
        after: null,
        title: "",
        ...(space.space.kind === "private" ? { sealed: "" } : {}),
      })
      .then((created) => {
        setPageId(created);
        onFocus("note");
      }, report);
  };

  useKeyboard((key: KeyEvent) => {
    if (focus !== "pages") return;
    const at = rows.findIndex((row) => row === page);
    const go = (by: number): void => {
      const next = rows[Math.max(0, Math.min(rows.length - 1, at + by))];
      if (next !== undefined) setPageId(next._id);
    };
    switch (key.name) {
      case "up":
      case "k":
        return go(-1);
      case "down":
      case "j":
        return go(1);
      case "left":
      case "h":
        return onFocus("spaces");
      case "right":
      case "l":
      case "tab":
      case "return":
        if (page !== undefined) onFocus("note");
        return;
      case "n":
        return write();
      case "x":
        if (page !== undefined && editable) {
          const next = rows[at + 1] ?? rows[at - 1];
          setPageId(next?._id ?? null);
          client.mutation(api.pages.trash, { id: page._id }).catch(report);
        }
        return;
    }
  });

  return (
    <>
      <box
        width={props.pagesWidth}
        flexShrink={0}
        flexDirection="column"
        paddingTop={1}
        border={["right"]}
        borderColor={focus === "pages" ? tone.muted : tone.faint}
      >
        {pageId !== null && chosen === undefined ? (
          <Boundary fallback={() => null}>
            <Follow id={pageId} onMoved={setPageId} />
          </Boundary>
        ) : null}
        {status === "LoadingFirstPage" ? (
          <Quiet> …</Quiet>
        ) : rows.length === 0 ? (
          <Quiet>{editable ? " n new page" : " No pages"}</Quiet>
        ) : (
          rows.map((row) => (
            <Row
              key={row._id}
              text={title(row) || "Untitled"}
              muted={title(row) === ""}
              current={row === page}
              focused={focus === "pages"}
            />
          ))
        )}
      </box>
      <box flexGrow={1} flexDirection="column">
        {page === undefined ? null : (
          <Note
            space={space}
            page={page._id}
            active={focus === "note"}
            onLeave={() => onFocus("pages")}
            report={report}
          />
        )}
      </box>
    </>
  );
}

function Follow(props: { id: Id<"pages">; onMoved: (id: Id<"pages">) => void }): ReactNode {
  const { id, onMoved } = props;
  const got = useQuery(api.pages.get, { id });
  const now = got?.page._id;
  useEffect(() => {
    if (now !== undefined && now !== id) onMoved(now);
  }, [id, now, onMoved]);
  return null;
}
