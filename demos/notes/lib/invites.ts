import { useMutation, usePaginatedQuery, type ConvexReactClient } from "convex/react";

import { api } from "../convex/_generated/api.ts";
import type { Doc, Id } from "../convex/_generated/dataModel.ts";
import { invite } from "../convex/_embedded/keys.ts";
import type { Failure, Failures } from "./failure.ts";
import { PAGE } from "./workspace.ts";

/** A member's role in a space. */
export type Role = Doc<"members">["role"];

/** The role an invite link adds its one person as. */
export type Linked = Doc<"invites">["role"];

export const ROLES: readonly Role[] = ["owner", "editor", "viewer"];

export const LINKED: readonly Linked[] = ["editor", "viewer"];

const NAMES = { owner: "Owner", editor: "Editor", viewer: "Viewer" } satisfies Record<Role, string>;

const MAY = {
  owner: "Writes pages and manages members",
  editor: "Writes pages",
  viewer: "Reads pages",
} satisfies Record<Role, string>;

/** "Editor". */
export function roleName(role: Role): string {
  return NAMES[role];
}

/** What a role may do: "Writes pages". */
export function roleLine(role: Role): string {
  return MAY[role];
}

/** A share sheet's last invite link: none yet, asked and not yet answered, shown, or refused. */
export type Minted =
  | { readonly kind: "none" }
  | { readonly kind: "asked" }
  | { readonly kind: "shown"; readonly link: string; readonly role: Linked }
  | { readonly kind: "failed"; readonly failure: Failure };

/** A share sheet's links to `space`: its open links a page at a time, and their removal. */
export function useLinks(space: Id<"spaces">) {
  const open = usePaginatedQuery(api.invites.list, { space }, { initialNumItems: PAGE });
  const remove = useMutation(api.invites.remove);
  return { open, remove };
}

/**
 * Minting invite links (docs/spec/sync/keys.yaml, Invited): the keyring's `Invite` answers the
 * token and the link, its text in the fragment no server receives, and the app's row of the
 * invite is filed under that token with the role it adds, which the joiner's `keys.unlock` of the
 * link answers too.
 */
export class Invites {
  /** @param url Where a link points: the web app's `/join`, or an app's own scheme. */
  constructor(
    private readonly client: ConvexReactClient,
    private readonly failures: Failures,
    private readonly url: string,
  ) {}

  /** A fresh link to `space` adding one person as `role`: shown once filed, or refused. */
  async mint(space: Id<"spaces">, role: Linked): Promise<Minted> {
    try {
      const { token, link } = await this.client.mutation(invite, {
        audience: space,
        url: this.url,
      });
      await this.client.mutation(api.invites.create, { space, token, role });
      return { kind: "shown", link, role };
    } catch (error) {
      return { kind: "failed", failure: this.failures.sharing(error) };
    }
  }
}
