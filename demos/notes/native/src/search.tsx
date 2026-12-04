import { api } from "$convex/_generated/api";
import { usePaginatedQuery, useQuery } from "convex/react";
import { useEffect, useRef, useState } from "react";
import { Pressable, StyleSheet, Text, View } from "react-native";
import {
  ScreenStackHeaderSearchBarView,
  SearchBar,
  type SearchBarCommands,
} from "react-native-screens";

import { navigator } from "./client";
import { Pushed } from "./screens";
import { SpaceBoundary, useSpaceName } from "./space-name";
import { named } from "./sidebar";
import {
  icon,
  ios,
  palettes,
  space,
  type,
  usePalette,
  useScheme,
  useWide,
  type Palette,
} from "./theme";
import { Empty, Group, Loading, Row, Section } from "./ui";
import { Icon } from "./icon";

import {
  opened,
  results,
  type Hit,
  type Result,
  type Snippet,
  type Space,
} from "../../lib/workspace";

const PAGE = 16;

/**
 * One search over every space (§8.2 Search): page titles, then the blocks whose text matched with
 * a line around the match. A private space's titles are matched on this device, since no index of
 * the deployment can read them; offline it answers what the device holds.
 */
export function SearchScreen({ screen, initial }: { screen: string; initial: string }) {
  const colors = usePalette();
  const [query, setQuery] = useState(initial);
  const bar = useRef<SearchBarCommands>(null);
  useEffect(() => {
    if (initial !== "") bar.current?.setText(initial);
    bar.current?.focus();
  }, [initial]);
  return (
    <Pushed
      screen={screen}
      title="Search"
      trailing={
        <ScreenStackHeaderSearchBarView>
          <SearchBar
            autoCapitalize="none"
            barTintColor={ios ? undefined : colors.background.primary}
            headerIconColor={colors.content.primary}
            hideWhenScrolling={false}
            hintTextColor={colors.content.tertiary}
            onChangeText={(event) => setQuery(event.nativeEvent.text)}
            placeholder="Search pages and text"
            placement="stacked"
            ref={bar}
            textColor={colors.content.primary}
            tintColor={colors.accent.base}
          />
        </ScreenStackHeaderSearchBarView>
      }
    >
      <SearchResults query={query} />
    </Pushed>
  );
}

/** What `query` finds in every space, as the search screen and iOS's home search list it. */
export function SearchResults({ query }: { query: string }) {
  const spaces = usePaginatedQuery(api.spaces.list, {}, { initialNumItems: 32 });
  const asked = query.trim();
  if (asked === "")
    return (
      <Empty
        body="Titles and the text of every block, in every space you belong to."
        glyph="search"
        title="Search your workspace"
      />
    );
  if (spaces.status === "LoadingFirstPage") return <Loading />;
  return spaces.results.map((space) => (
    <SpaceBoundary key={space.space._id} sealed={null}>
      <SpaceResults query={asked} space={space} />
    </SpaceBoundary>
  ));
}

function SpaceResults({ space, query }: { space: Space; query: string }) {
  return space.space.kind === "private" ? (
    <PrivateResults query={query} space={space} />
  ) : (
    <SharedResults query={query} space={space} />
  );
}

function SharedResults({ space, query }: { space: Space; query: string }) {
  const id = space.space._id;
  const titles = usePaginatedQuery(
    api.pages.search,
    { space: id, query },
    { initialNumItems: PAGE },
  );
  const hits = usePaginatedQuery(
    api.blocks.search,
    { space: id, query },
    { initialNumItems: PAGE },
  );
  if (titles.status === "LoadingFirstPage" || hits.status === "LoadingFirstPage")
    return <Loading />;
  return <Found found={results(titles.results, hits.results, query)} space={space} />;
}

function PrivateResults({ space, query }: { space: Space; query: string }) {
  const pages = usePaginatedQuery(
    api.pages.list,
    { space: space.space._id },
    { initialNumItems: 64 },
  );
  if (pages.status === "LoadingFirstPage") return <Loading />;
  return <Found found={opened(pages.results, query)} space={space} />;
}

function Found({ space, found }: { space: Space; found: readonly Result[] }) {
  const wide = useWide();
  const name = useSpaceName(space);
  if (found.length === 0) return null;
  const pages = found.flatMap((result) => (result.kind === "page" ? [result.page] : []));
  const text = found.flatMap((result) => (result.kind === "text" ? [result] : []));
  return (
    <>
      <Section title={name ?? ""} />
      <Group>
        {pages.map((page) => (
          <Row
            emoji={page.icon}
            glyph="page"
            key={page._id}
            onPress={() => navigator.open(page.space, page._id, wide)}
            title={named(page)}
          />
        ))}
        {text.map(({ hit, snippet }) => (
          <HitRow hit={hit} key={hit._id} snippet={snippet} />
        ))}
      </Group>
    </>
  );
}

/** A block that matched: its page's name, and the line of its text around the match. */
function HitRow({ hit, snippet }: { hit: Hit; snippet: Snippet }) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const wide = useWide();
  const read = useQuery(api.pages.get, { id: hit.page });
  const title = read === undefined || read === null ? "" : named(read.page);
  return (
    <Pressable
      accessibilityRole="button"
      android_ripple={{ color: colors.background.hover }}
      onPress={() => navigator.open(hit.space, hit.page, wide)}
      style={({ pressed }) => [styles.hit, ios && pressed && styles.pressed]}
    >
      <View style={styles.hitHead}>
        <Icon color={colors.content.secondary} name="text" size={icon.md} />
        <Text numberOfLines={1} style={styles.hitTitle}>
          {title}
        </Text>
      </View>
      <Text numberOfLines={2} style={styles.snippet}>
        {snippet.text.slice(0, snippet.from)}
        <Text style={styles.match}>{snippet.text.slice(snippet.from, snippet.to)}</Text>
        {snippet.text.slice(snippet.to)}
      </Text>
    </Pressable>
  );
}

function sheet(colors: Palette) {
  return StyleSheet.create({
    hit: { gap: space.xs, paddingHorizontal: space.lg, paddingVertical: space.sm },
    pressed: { backgroundColor: colors.background.hover },
    hitHead: { flexDirection: "row", alignItems: "center", gap: space.sm },
    hitTitle: {
      flex: 1,
      fontFamily: type.family,
      fontSize: ios ? type.size.body : type.size.label,
      fontWeight: "500",
      color: colors.content.primary,
    },
    match: { backgroundColor: colors.background.selected, color: colors.content.primary },
    snippet: {
      paddingLeft: icon.md + space.sm,
      fontFamily: type.family,
      fontSize: type.size.footnote,
      lineHeight: type.size.footnote * type.leading.body,
      color: colors.content.secondary,
    },
  });
}

const sheets = { light: sheet(palettes.light), dark: sheet(palettes.dark) };
