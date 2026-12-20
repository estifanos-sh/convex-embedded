import { api } from "$convex/_generated/api";
import { usePaginatedQuery } from "convex/react";
import { useContext, useEffect, useRef } from "react";
import { Linking } from "react-native";

import { Shelf } from "./bodies";
import { client, drill, joins, navigator } from "./client";
import type { Route } from "./navigator";
import { useWide } from "./theme";

import { decodeInvite } from "../../lib/invite";
import { decodePageId, decodeSpaceId, SPACES } from "../../lib/workspace";
import { useSignal } from "./signal";

/** The space and page a link names, as `pages:get` answers for it; `undefined` for none. */
async function decodePage(text: string | undefined) {
  const id = decodePageId(text);
  if (id === undefined) return undefined;
  const got = await client.query(api.pages.get, { id }).catch(() => null);
  return got === null ? undefined : { space: got.page.space, page: got.page._id };
}

/** The space a link names, as `spaces:get` answers for it; `undefined` for none. */
async function decodeSpace(text: string | undefined) {
  const id = decodeSpaceId(text);
  if (id === undefined) return undefined;
  const got = await client.query(api.spaces.get, { id }).catch(() => null);
  return got === null ? undefined : got.space._id;
}

/**
 * Where a link lands, `convex-embedded-demo://<where>/<id>`: a page (`page`, or its `history` or
 * `comments`), a space's `share`, `search?q=`, `trash`, `settings`, `devices`, or the workspace
 * (`home`); an invite link lands on its join. An id this device holds no space or page of lands nowhere.
 */
async function routes(url: string): Promise<readonly Route[] | undefined> {
  const match = /^[a-z-]+:\/\/([a-z]+)(?:\/([^?#]+))?(?:\?q=([^#]*))?/.exec(url);
  if (match === null) return undefined;
  const [, where, id, query] = match;
  const page = await decodePage(id);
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
      const space = (await decodeSpace(id)) ?? page?.space;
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
 * Follows the link the app opened with and each one after. A drill or an invite needs no space,
 * so it is followed at once, offline on a store that has never synced too; a link to a space or a
 * page once the spaces have answered.
 */
export function Links() {
  const wide = useWide();
  const listed = usePaginatedQuery(api.spaces.list, {}, { initialNumItems: SPACES });
  const held = listed.status === "LoadingFirstPage" ? undefined : listed.results;
  const bodies = useContext(Shelf);
  const drilled = useSignal(drill);
  const launched = useRef(false);
  const opened = useRef(false);
  useEffect(() => {
    drilled?.launch(bodies);
    const follow = (url: string | null | undefined) => {
      if (url == null) return;
      const invite = decodeInvite(url);
      if (invite === undefined) return;
      if (invite.kind === "whole") joins.open(invite.text);
      navigator.reset([{ kind: "join", invite }]);
    };
    if (!launched.current) {
      launched.current = true;
      void Linking.getInitialURL().then(follow);
    }
    const subscription = Linking.addEventListener("url", ({ url }) => {
      drilled?.follow(url, bodies);
      follow(url);
    });
    return () => subscription.remove();
  }, [bodies, drilled]);
  useEffect(() => {
    if (held === undefined) return;
    drilled?.spaces.write(held);
    const follow = async (url: string | null | undefined) => {
      const landed = url == null ? undefined : await routes(url);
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
    const subscription = Linking.addEventListener("url", ({ url }) => void follow(url));
    return () => subscription.remove();
  }, [drilled, held, wide]);
  return null;
}
