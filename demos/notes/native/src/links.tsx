import { api } from "$convex/_generated/api";
import { usePaginatedQuery } from "convex/react";
import { useEffect, useRef } from "react";
import { Linking } from "react-native";

import { client, drill, failures, joins, menus, navigator } from "./client";
import type { Drill } from "./drill";
import type { Route } from "./navigator";
import { useWide } from "./theme";

import { detail } from "../../lib/failure";
import { decodeInvite } from "../../lib/invite";
import { decodePageId, decodeSpaceId, PAGE } from "../../lib/workspace";
import { useSignal } from "../../lib/hooks";

/** The space and page a link names, as `pages:get` answers for it; `undefined` for none. */
async function decodePage(text: string | undefined) {
  const id = decodePageId(text);
  if (id === undefined) return undefined;
  const got = await client.query(api.pages.get, { id });
  return got === null ? undefined : { space: got.page.space, page: got.page._id };
}

/** The space a link names, as `spaces:get` answers for it; `undefined` for none. */
async function decodeSpace(text: string | undefined) {
  const id = decodeSpaceId(text);
  if (id === undefined) return undefined;
  const got = await client.query(api.spaces.get, { id });
  return got === null ? undefined : got.space._id;
}

/**
 * Where a link lands, `convex-embedded-demo://<where>/<id>`: a page (`page`, or its `history` or
 * `comments`), a space's `share`, `search?q=`, `trash`, `settings`, `devices`, or the workspace
 * (`home`); an invite link lands on its join. An id no space or page answers for lands nowhere.
 */
async function routes(url: string): Promise<readonly Route[] | undefined> {
  const match = /^[a-z-]+:\/\/([a-z]+)(?:\/([^?#]+))?(?:\?q=([^#]*))?/.exec(url);
  if (match === null) return undefined;
  const [, where, id, query] = match;
  switch (where) {
    case "home":
      return [];
    case "page": {
      const page = await decodePage(id);
      return page === undefined ? undefined : [{ kind: "page", ...page }];
    }
    case "history":
    case "comments": {
      const page = await decodePage(id);
      return page === undefined
        ? undefined
        : [
            { kind: "page", ...page },
            { kind: where, ...page },
          ];
    }
    case "share": {
      const space = await decodeSpace(id);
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

/**
 * Follows the link the app opened with and each one after: a drill, an invite to its join, and a
 * link to a space or a page to the screens its id names, as `pages:get` or `spaces:get` answers
 * for it. A read refused (offline, a field this device holds only as a manifest) says why.
 */
export function Links() {
  const wide = useWide();
  const drilled = useSignal(drill);
  const launched = useRef(false);
  useEffect(() => {
    drilled?.launch();
    const land = (landed: readonly Route[] | undefined) => {
      if (landed === undefined) return;
      const shown = landed.find((route) => route.kind === "page");
      if (wide && shown?.kind === "page") {
        navigator.open(shown.space, shown.page, true);
        navigator.reset(landed.filter((route) => route.kind !== "page"));
        return;
      }
      navigator.reset(landed);
    };
    const follow = (url: string | null | undefined) => {
      if (url == null) return;
      const invite = decodeInvite(url);
      if (invite === undefined) {
        routes(url).then(land, (error: unknown) =>
          menus.confirm("That link didn’t open", detail(failures.decode(error)), "OK", () => {}),
        );
        return;
      }
      if (invite.kind === "whole") joins.open(invite.text);
      navigator.reset([{ kind: "join", invite }]);
    };
    if (!launched.current) {
      launched.current = true;
      void Linking.getInitialURL().then(follow);
    }
    const subscription = Linking.addEventListener("url", ({ url }) => {
      drilled?.follow(url);
      follow(url);
    });
    return () => subscription.remove();
  }, [drilled, wide]);
  return drilled === undefined ? null : <Listed drill={drilled} />;
}

/** The spaces the sidebar reads, handed to a bench build's drill. */
function Listed({ drill }: { drill: Drill }) {
  const listed = usePaginatedQuery(api.spaces.list, {}, { initialNumItems: PAGE });
  const held = listed.status === "LoadingFirstPage" ? undefined : listed.results;
  useEffect(() => {
    if (held !== undefined) drill.spaces.write(held);
  }, [drill, held]);
  return null;
}
