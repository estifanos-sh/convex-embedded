import { api } from "$convex/_generated/api";
import { usePaginatedQuery, useQuery } from "convex/react";
import { useEffect, useRef, useState } from "react";
import { Pressable, StyleSheet, Text, TextInput } from "react-native";
import {
  ScreenStackHeaderSearchBarView,
  SearchBar,
  type SearchBarCommands,
} from "react-native-screens";

import { navigator } from "./client";
import { Pushed } from "./screens";
import { SpaceBoundary, useSpaceName } from "./space-name";
import { named } from "./commands";
import {
  caret,
  ios,
  palettes,
  space,
  text,
  usePalette,
  useScheme,
  useWide,
  type Palette,
} from "./theme";
import { Empty, Group, Loading, Row, Section } from "./ui";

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
      field={
        ios ? undefined : (
          <TextInput
            accessibilityLabel="Search"
            autoCapitalize="none"
            autoFocus
            defaultValue={initial}
            onChangeText={setQuery}
            placeholder="Search pages and text"
            placeholderTextColor={colors.content.secondary}
            returnKeyType="search"
            {...caret(colors)}
            style={[text.body, { color: colors.content.primary }]}
            underlineColorAndroid="transparent"
          />
        )
      }
      bar={
        <ScreenStackHeaderSearchBarView>
          <SearchBar
            autoCapitalize="none"
            headerIconColor={colors.content.primary}
            hideWhenScrolling={false}
            hintTextColor={colors.content.tertiary}
            onChangeText={(event) => setQuery(event.nativeEvent.text)}
            placeholder="Search pages and text"
            placement="stacked"
            ref={bar}
            textColor={colors.content.primary}
            tintColor={colors.content.primary}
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
        body="Titles and the text of every page, in every space you belong to."
        title="Search your notes"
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
      <Text numberOfLines={1} style={[text.body, styles.hitTitle]}>
        {title}
      </Text>
      <Text numberOfLines={2} style={[text.subhead, styles.snippet]}>
        {snippet.text.slice(0, snippet.from)}
        <Text style={styles.match}>{snippet.text.slice(snippet.from, snippet.to)}</Text>
        {snippet.text.slice(snippet.to)}
      </Text>
    </Pressable>
  );
}

function sheet(colors: Palette) {
  return StyleSheet.create({
    hit: {
      gap: 2,
      paddingHorizontal: ios ? space.lg : space.xl,
      paddingVertical: space.md,
      backgroundColor: ios ? colors.background.secondary : "transparent",
    },
    pressed: { backgroundColor: colors.background.hover },
    hitTitle: { color: colors.content.primary },
    match: { color: colors.content.primary, fontWeight: "600" },
    snippet: { color: colors.content.secondary },
  });
}

const sheets = { light: sheet(palettes.light), dark: sheet(palettes.dark) };
