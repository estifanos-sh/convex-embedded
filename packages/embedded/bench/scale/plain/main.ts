/// <reference lib="dom" />
// Plain Convex beside the web demo (`bench/scale/web.ts`): a space's pages through `plain:list`
// and Convex's own `usePaginatedQuery`, in the demo's list markup (`web/src/page.tsx`, `SpaceView`;
// `web/src/ui.tsx`, `More`), against the deployment its `?convex=` names, signed in by the token
// the run left in `localStorage`. Never shipped.
import { ConvexProvider, ConvexReactClient, usePaginatedQuery } from "convex/react";
import { makeFunctionReference } from "convex/server";
import { createElement as h, useEffect, useEffectEvent, useRef, type ReactElement } from "react";
import { createRoot } from "react-dom/client";

const PAGE = 64;
const url = new URLSearchParams(location.search).get("convex") ?? "";
const token = `__convexAuthJWT_${url.replace(/[^a-zA-Z0-9]/g, "")}`;
const list = makeFunctionReference<"query">("plain:list");
const edits = makeFunctionReference<"query">("plain:edits");
const children = makeFunctionReference<"query">("plain:children");
type Row = { _id: string; text: string; updatedAt: number };

function More(props: { status: string; onMore: () => void }): ReactElement | null {
  const mark = useRef<HTMLDivElement>(null);
  const { status } = props;
  const onMore = useEffectEvent(props.onMore);
  useEffect(() => {
    const node = mark.current;
    if (node === null || status !== "CanLoadMore") return;
    const seen = new IntersectionObserver((entries) => {
      if (entries.some((entry) => entry.isIntersecting)) onMore();
    });
    seen.observe(node);
    return () => seen.disconnect();
  }, [status]);
  if (status === "LoadingMore") return h("div", null, "Loading");
  if (status !== "CanLoadMore") return null;
  return h("div", { ref: mark, style: { height: 1 } });
}

function Space(props: { space: string }): ReactElement {
  const pages = usePaginatedQuery(list, { space: props.space }, { initialNumItems: PAGE });
  usePaginatedQuery(edits, { space: props.space }, { initialNumItems: PAGE });
  usePaginatedQuery(children, { space: props.space, parent: null }, { initialNumItems: PAGE });
  const rows = pages.results as Row[];
  return h(
    "div",
    { style: { height: "100vh", overflow: "auto" } },
    h(
      "div",
      {
        className: "mx-auto flex w-full max-w-3xl flex-col",
        "data-loaded": rows.length,
        style: { maxWidth: 768, margin: "0 auto" },
      },
      ...rows.map((row) =>
        h(
          "a",
          {
            key: row._id,
            href: `#/page/${row._id}`,
            style: { display: "flex", height: 36, alignItems: "center", gap: 8 },
          },
          h("span", { style: { flex: 1 } }, row.text),
          h("span", null, new Date(row.updatedAt).toLocaleDateString()),
        ),
      ),
      h(More, { key: "more", status: pages.status, onMore: () => pages.loadMore(PAGE) }),
    ),
  );
}

const client = new ConvexReactClient(url);
client.setAuth(async () => localStorage.getItem(token));
const space = decodeURIComponent(location.hash.replace(/^#\/space\//, ""));
const root = document.getElementById("root");
if (root !== null)
  createRoot(root).render(h(ConvexProvider, { client }, space === "" ? null : h(Space, { space })));
