import { api } from "$convex/_generated/api";
import { usePaginatedQuery } from "convex/react";
import { useContext, useEffect, useRef } from "react";
import { Linking } from "react-native";

import { Shelf } from "./bodies";
import { drill, navigator } from "./client";
import type { Route } from "./navigator";
import { useWide } from "./theme";

import type { Space } from "../../lib/workspace";

/** The space and page a link names, found among the spaces this device holds. */
function decodePage(spaces: readonly Space[], text: string | undefined) {
  for (const space of spaces)
    for (const node of space.space.pages)
      if (node.page === text) return { space: space.space._id, page: node.page };
  return undefined;
}

function decodeSpace(spaces: readonly Space[], text: string | undefined) {
  return spaces.find((space) => space.space._id === text)?.space._id;
}

/**
 * Where a link lands, `convex-embedded-demo://<where>/<id>`: a page (`page`, or its `history` or
 * `comments`), a space's `share`, `search?q=`, `trash`, `settings`, `devices`, or the workspace
 * (`home`). An id this device holds no space or page of lands nowhere.
 */
function routes(spaces: readonly Space[], url: string): readonly Route[] | undefined {
  const match = /^[a-z-]+:\/\/([a-z]+)(?:\/([^?#]+))?(?:\?q=([^#]*))?/.exec(url);
  if (match === null) return undefined;
  const [, where, id, query] = match;
  const page = decodePage(spaces, id);
  switch (where) {
    case "home":
      return [];
    case "page":
      return page === undefined ? undefined : [{ kind: "page", ...page }];
    case "history":
    case "comments":
      return page === undefined
        ? undefined
        : [
            { kind: "page", ...page },
            { kind: where, ...page },
          ];
    case "share": {
      const space = decodeSpace(spaces, id) ?? page?.space;
      return space === undefined ? undefined : [{ kind: "share", space }];
    }
    case "search":
      return [{ kind: "search", query: decodeURIComponent(query ?? "") }];
    case "trash":
      return [{ kind: "trash" }];
    case "settings":
      return [{ kind: "settings" }];
    case "devices":
      return [{ kind: "settings" }, { kind: "devices" }];
    default:
      return undefined;
  }
}

/** Follows the link the app opened with and each one after, once the spaces have answered. */
export function Links() {
  const wide = useWide();
  const spaces = usePaginatedQuery(api.spaces.list, {}, { initialNumItems: 64 });
  const ready = spaces.status !== "LoadingFirstPage";
  const held = spaces.results;
  const bodies = useContext(Shelf);
  const opened = useRef(false);
  useEffect(() => {
    if (!ready) return;
    drill.spaces.write(held);
    drill.launch(bodies);
    const follow = (url: string | null | undefined) => {
      drill.follow(url ?? null, bodies);
      const landed = url == null ? undefined : routes(held, url);
      if (landed === undefined) return;
      const shown = landed.find((route) => route.kind === "page");
      if (wide && shown?.kind === "page") {
        navigator.open(shown.space, shown.page, true);
        navigator.reset(landed.filter((route) => route.kind !== "page"));
        return;
      }
      navigator.reset(landed);
    };
    if (!opened.current) {
      opened.current = true;
      void Linking.getInitialURL().then(follow);
    }
    const subscription = Linking.addEventListener("url", ({ url }) => follow(url));
    return () => subscription.remove();
  }, [bodies, held, ready, wide]);
  return null;
}
