import { api } from "$convex/_generated/api";
import type { Id } from "$convex/_generated/dataModel";
import { useMutation, usePaginatedQuery } from "convex/react";
import { useEffect, useState } from "react";
import { View } from "react-native";

import { menus } from "./client";
import { said } from "./failure";
import { Pushed } from "./screens";
import { SpaceBoundary, useSpaceName } from "./space-name";
import { named } from "./sidebar";
import { space as spacing, usePalette } from "./theme";
import { Banner, Empty, Group, IconButton, Loading, Row, Section } from "./ui";
import { ago } from "./when";

import { type Space } from "../../lib/workspace";

/**
 * Trash (§8.2): every space's trashed pages, newest first, each restorable to where it was or
 * deleted for good; the deployment deletes what stays 30 days.
 */
export function TrashScreen({ screen }: { screen: string }) {
  const spaces = usePaginatedQuery(api.spaces.list, {}, { initialNumItems: 32 });
  const [held, setHeld] = useState<ReadonlyMap<Id<"spaces">, number>>(new Map());
  const [failure, setFailure] = useState<string | null>(null);
  const counted = (space: Id<"spaces">, count: number) =>
    setHeld((was) => (was.get(space) === count ? was : new Map(was).set(space, count)));
  const answered =
    spaces.status !== "LoadingFirstPage" &&
    spaces.results.every((space) => held.has(space.space._id));
  const empty = answered && [...held.values()].every((count) => count === 0);
  return (
    <Pushed screen={screen} title="Trash">
      {failure === null ? null : (
        <View style={{ paddingHorizontal: spacing.lg }}>
          <Banner action="Dismiss" message={failure} onPress={() => setFailure(null)} />
        </View>
      )}
      {spaces.status === "LoadingFirstPage" ? <Loading /> : null}
      {empty ? (
        <Empty
          body="Pages you move to the trash stay here for 30 days, then are deleted for good."
          glyph="trash"
          title="Trash is empty"
        />
      ) : null}
      {spaces.results.map((space) => (
        <SpaceBoundary key={space.space._id} sealed={null}>
          <Trashed onCount={counted} onFailed={(error) => setFailure(said(error))} space={space} />
        </SpaceBoundary>
      ))}
    </Pushed>
  );
}

function Trashed({
  space,
  onCount,
  onFailed,
}: {
  space: Space;
  onCount: (space: Id<"spaces">, count: number) => void;
  onFailed: (error: unknown) => void;
}) {
  const colors = usePalette();
  const id = space.space._id;
  const pages = usePaginatedQuery(api.pages.trashed, { space: id }, { initialNumItems: 32 });
  const restore = useMutation(api.pages.restore);
  const purge = useMutation(api.pages.purge);
  const name = useSpaceName(space);
  const count = pages.status === "LoadingFirstPage" ? undefined : pages.results.length;
  useEffect(() => {
    if (count !== undefined) onCount(id, count);
  }, [count, id, onCount]);
  if (count === undefined || count === 0) return null;
  const editor = space.member.role !== "viewer";
  const now = Date.now();
  return (
    <>
      <Section title={name ?? ""} />
      <Group>
        {pages.results.map((page) => (
          <Row
            detail={`Trashed ${ago(page.trashedAt ?? page.updatedAt, now).toLowerCase()}`}
            emoji={page.icon}
            glyph="page"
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
                  color={colors.content.accent}
                  glyph="restore"
                  label={`Restore ${named(page)}`}
                  onPress={() => void restore({ id: page._id }).catch(onFailed)}
                />
              ) : null
            }
          />
        ))}
      </Group>
    </>
  );
}
