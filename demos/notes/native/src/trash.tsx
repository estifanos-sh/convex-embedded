import { api } from "$convex/_generated/api";
import { useMutation, usePaginatedQuery, useQuery } from "convex/react";
import { useState } from "react";

import { menus, failures } from "./client";
import { type Failure } from "../../lib/failure";
import { Pushed } from "./screens";
import { named } from "./commands";
import { spaceTitle } from "../../lib/workspace";
import { counted, none, Told, type Tally } from "./tally";
import { Banner, Group, IconButton, Loading, Row, Section } from "./ui";
import { useNow } from "./when";
import { ago } from "../../lib/when";

import { type Space } from "../../lib/workspace";

/**
 * Trash (§8.2): every space's trashed pages, newest first, each restorable to where it was or
 * deleted for good; the deployment deletes what stays 30 days.
 */
export function TrashScreen({ screen }: { screen: string }) {
  const spaces = useQuery(api.spaces.list, {});
  const [failure, setFailure] = useState<Failure | null>(null);
  return (
    <Pushed screen={screen} title="Trash">
      {failure === null ? null : (
        <Banner action="Dismiss" failure={failure} onPress={() => setFailure(null)} />
      )}
      {spaces === undefined ? (
        <Loading />
      ) : (
        <Trashed
          onFailed={(error) => setFailure(failures.decode(error))}
          spaces={spaces}
          tally={none}
        />
      )}
    </Pushed>
  );
}

type Spaces = {
  spaces: readonly Space[];
  tally: Tally;
  onFailed: (error: unknown) => void;
};

/** Each space's trashed pages in turn, each carrying what those before it showed to the next. */
function Trashed({ spaces, tally, onFailed }: Spaces) {
  const [space, ...rest] = spaces;
  if (space === undefined) {
    return (
      <Told
        empty={{
          title: "Trash is empty",
          body: "Pages you move to Trash stay here for 30 days, then are deleted for good.",
        }}
        tally={tally}
      />
    );
  }
  return (
    <SpaceTrash
      key={space.space._id}
      onFailed={onFailed}
      space={space}
      spaces={rest}
      tally={tally}
    />
  );
}

/** How many of a space's trashed pages the screen asks for at a time. */
const TRASH = 50;

/** One space's trashed pages, then the spaces after it (`spaces`). */
function SpaceTrash({ space, spaces, tally, onFailed }: Spaces & { space: Space }) {
  const id = space.space._id;
  const {
    results: pages,
    status,
    loadMore,
  } = usePaginatedQuery(api.pages.trashed, { space: id }, { initialNumItems: TRASH });
  const restore = useMutation(api.pages.restore);
  const purge = useMutation(api.pages.purge);
  const name = spaceTitle(space);
  const now = useNow();
  const after = (
    <Trashed
      onFailed={onFailed}
      spaces={spaces}
      tally={counted(tally, status === "LoadingFirstPage" ? undefined : pages.length)}
    />
  );
  if (pages.length === 0) return after;
  const editor = space.member.role !== "viewer";
  return (
    <>
      <Section title={name ?? ""} />
      <Group>
        {pages.map((page) => (
          <Row
            detail={`Moved here ${ago(page.trashedAt ?? page.updatedAt, now)}`}
            emoji={page.icon}
            key={page._id}
            onLongPress={
              editor
                ? () =>
                    menus.show(named(page), [
                      {
                        label: "Restore",
                        glyph: "restore",
                        run: () => void restore({ id: page._id }).catch(onFailed),
                      },
                      {
                        label: "Delete forever",
                        glyph: "trash",
                        destructive: true,
                        run: () =>
                          menus.confirm(
                            "Delete forever?",
                            `“${named(page)}” and its subpages are deleted on every device. This cannot be undone.`,
                            "Delete forever",
                            () => void purge({ id: page._id }).catch(onFailed),
                          ),
                      },
                    ])
                : undefined
            }
            title={named(page)}
            trailing={
              editor ? (
                <IconButton
                  glyph="restore"
                  label={`Restore ${named(page)}`}
                  onPress={() => void restore({ id: page._id }).catch(onFailed)}
                />
              ) : null
            }
          />
        ))}
        {status === "Exhausted" ? null : (
          <Row
            {...(status === "CanLoadMore" ? { onPress: () => loadMore(TRASH) } : {})}
            title={status === "CanLoadMore" ? "More pages" : "Loading…"}
          />
        )}
      </Group>
      {after}
    </>
  );
}
