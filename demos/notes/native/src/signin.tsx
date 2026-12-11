import { useQuery } from "convex/react";
import { useContext, useEffect, useState } from "react";
import { KeyboardAvoidingView, Linking, ScrollView, StyleSheet, Text, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";

import { Shelf } from "./bodies";
import { QueryBoundary } from "./boundary";
import { account, drill } from "./client";
import { devices } from "./keys";
import { DeviceMark } from "./mark";
import { ios, palettes, space, text, usePalette, useScheme, type Palette } from "./theme";
import { Button, Field } from "./ui";

/** The size of the mark at the head of the first screen. */
const MARK = 56;

/**
 * The first screen: the name this device signs in as, under this device's own mark, made from its
 * key the moment the store opened, the same mark its other devices will show for it.
 */
export function SignInScreen() {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const insets = useSafeAreaInsets();
  const [name, setName] = useState("");
  const submit = () => account.signIn(name);
  const bodies = useContext(Shelf);
  useEffect(() => {
    drill.launch(bodies);
    const subscription = Linking.addEventListener("url", ({ url }) => drill.follow(url, bodies));
    return () => subscription.remove();
  }, [bodies]);
  return (
    <KeyboardAvoidingView behavior={ios ? "padding" : undefined} style={styles.screen}>
      <ScrollView
        contentContainerStyle={[
          styles.content,
          { paddingTop: insets.top + 96, paddingBottom: insets.bottom + space.xxl },
        ]}
        keyboardShouldPersistTaps="handled"
      >
        <View style={styles.mark}>
          <QueryBoundary fallback={() => null}>
            <ThisDevice surface={colors.background.secondary} />
          </QueryBoundary>
        </View>
        <Text accessibilityRole="header" style={[text.page, styles.title]}>
          Sign in
        </Text>
        <Text style={[text.prose, styles.lede]}>Your pages on every device, online or not.</Text>
        <View style={styles.form}>
          <Field
            accessibilityLabel="Your name"
            autoCapitalize="words"
            autoComplete="name"
            autoCorrect={false}
            onChangeText={setName}
            onSubmitEditing={submit}
            placeholder="Your name"
            returnKeyType="go"
            style={styles.field}
            textContentType="name"
            value={name}
          />
          <Button disabled={name.trim() === ""} label="Continue" onPress={submit} />
        </View>
        <Text style={[text.footnote, styles.footnote]}>
          Signing in with the same name on another device lets you add it.
        </Text>
      </ScrollView>
    </KeyboardAvoidingView>
  );
}

/** This device's mark, once its keys answer. */
function ThisDevice({ surface }: { surface: string }) {
  const listed = useQuery(devices, {});
  const current = listed?.find((each) => each.current);
  if (current === undefined) return null;
  return <DeviceMark of={current.device} size={MARK} surface={surface} />;
}

function sheet(colors: Palette) {
  return StyleSheet.create({
    screen: { flex: 1, backgroundColor: colors.background.secondary },
    content: { flexGrow: 1, paddingHorizontal: ios ? space.xl : space.xxl },
    mark: { height: MARK, marginBottom: space.xxl },
    title: { color: colors.content.primary },
    lede: { marginTop: space.sm, maxWidth: 320, color: colors.content.secondary },
    form: { marginTop: space.xxxl, maxWidth: 440, gap: space.md },
    field: ios ? { backgroundColor: colors.background.primary } : {},
    footnote: { marginTop: space.md, maxWidth: 440, color: colors.content.secondary },
  });
}

const sheets = { light: sheet(palettes.light), dark: sheet(palettes.dark) };
