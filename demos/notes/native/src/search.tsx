import { api } from "$convex/_generated/api";
import { usePaginatedQuery, useQuery } from "convex/react";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { Pressable, StyleSheet, Text, TextInput } from "react-native";
import {
  ScreenStackHeaderSearchBarView,
  SearchBar,
  type SearchBarCommands,
} from "react-native-screens";

import { navigator } from "./client";
import { Pushed } from "./screens";
import { named } from "./commands";
import { SPACES, spaceTitle } from "../../lib/workspace";
import { more } from "./trash";
import { counted, none, Told, type Tally } from "./tally";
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
import { Further, Group, Loading, Row, Section } from "./ui";

import {
  opened,
  results,
  type Hit,
  type Result,
  type Snippet,
  type Space,
} from "../../lib/workspace";

const PAGE = 16;

/** How many of a private space's pages, most recently edited first, its search reads at a time. */
const OPENED = 256;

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
  const spaces = usePaginatedQuery(api.spaces.list, {}, { initialNumItems: SPACES });
  const asked = query.trim();
  if (asked === "") return null;
  if (spaces.status === "LoadingFirstPage") return <Loading />;
  return (
    <Regions
      more={more(spaces.status, () => spaces.loadMore(SPACES))}
      query={asked}
      spaces={spaces.results}
      tally={none}
    />
  );
}

type Spaces = { spaces: readonly Space[]; more: ReactNode; query: string; tally: Tally };

type Region = Spaces & { space: Space };

/** Each space's matches in turn, each carrying what those before it showed to the next. */
function Regions({ spaces, more, query, tally }: Spaces) {
  const [space, ...rest] = spaces;
  if (space === undefined)
    return <Told empty={{ title: "No results" }} more={more} tally={tally} />;
  const region = { space, spaces: rest, more, query, tally };
  return space.space.kind === "private" ? (
    <PrivateResults key={space.space._id} {...region} />
  ) : (
    <SharedResults key={space.space._id} {...region} />
  );
}

function SharedResults({ space, spaces, more, query, tally }: Region) {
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
  const found =
    titles.status === "LoadingFirstPage" || hits.status === "LoadingFirstPage"
      ? undefined
      : results(titles.results, hits.results, query);
  return (
    <Found found={found} more={more} query={query} space={space} spaces={spaces} tally={tally} />
  );
}

function PrivateResults({ space, spaces, more, query, tally }: Region) {
  const pages = usePaginatedQuery(
    api.pages.list,
    { space: space.space._id },
    { initialNumItems: OPENED },
  );
  const found = pages.status === "LoadingFirstPage" ? undefined : opened(pages.results, query);
  // A sealed title is matched on this device, so the space's pages read on as the results end,
  // and no region says "No results" while they do.
  const further =
    pages.status === "Exhausted" ? (
      more
    ) : (
      <>
        <Further onMore={() => pages.loadMore(OPENED)} status={pages.status} />
        {more}
      </>
    );
  return (
    <Found found={found} more={further} query={query} space={space} spaces={spaces} tally={tally} />
  );
}

/** One space's matches, `undefined` while asked, then the spaces after it. */
function Found({
  space,
  spaces,
  more,
  query,
  tally,
  found,
}: Region & { found: readonly Result[] | undefined }) {
  const wide = useWide();
  const name = spaceTitle(space);
  const after = (
    <Regions more={more} query={query} spaces={spaces} tally={counted(tally, found?.length)} />
  );
  if (found === undefined || found.length === 0) return after;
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
      {after}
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
