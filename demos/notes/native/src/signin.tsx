import { api } from "$convex/_generated/api";
import { useQuery } from "convex/react";
import { useContext, useEffect, useState } from "react";
import { KeyboardAvoidingView, Linking, ScrollView, StyleSheet, Text, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";

import { Shelf } from "./bodies";
import { QueryBoundary } from "./boundary";
import { account, drill } from "./client";
import { useSignInWithUsernamePasskey } from "./passkey";
import { devices } from "./keys";
import { DeviceMark } from "./mark";
import { ios, palettes, space, text, usePalette, useScheme, type Palette } from "./theme";
import { Button, Field } from "./ui";

import { explain } from "../../lib/passkey";

/** The size of the mark at the head of the first screen. */
const MARK = 56;

/**
 * The first screen: a username and a passkey (`convex/auth.ts`), under this device's own mark, made
 * from its key the moment the store opened, the same mark its other devices will show for it. A
 * free username makes an account with a new passkey, a taken one asks for its passkey. The sign-in
 * is published to `account`, so a drill's `name:` step signs in as a tap does.
 */
export function SignInScreen() {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const insets = useSafeAreaInsets();
  const [name, setName] = useState("");
  const [refused, setRefused] = useState<string | null>(null);
  const { signIn, pending } = useSignInWithUsernamePasskey(api.auth);
  useEffect(() => {
    account.state.write({
      kind: "signedOut",
      pending,
      refused,
      signIn: (username) => {
        setRefused(null);
        void signIn({ username }).then((result) => {
          if (result.status === "error") setRefused(explain(result.userError));
        });
      },
    });
  }, [pending, refused, signIn]);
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
            accessibilityLabel="Username"
            autoCapitalize="none"
            autoComplete="username"
            autoCorrect={false}
            onChangeText={setName}
            onSubmitEditing={submit}
            placeholder="Username"
            returnKeyType="go"
            style={styles.field}
            textContentType="username"
            value={name}
          />
          <Button
            disabled={name.trim() === "" || pending}
            label={pending ? "Waiting for your passkey…" : "Continue with a passkey"}
            onPress={submit}
          />
        </View>
        {refused === null ? null : (
          <Text accessibilityRole="alert" style={[text.footnote, styles.refused]}>
            {refused}
          </Text>
        )}
        <Text style={[text.footnote, styles.footnote]}>
          A new username makes an account with a passkey on this device; a taken one asks for its
          passkey.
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
    refused: { marginTop: space.md, maxWidth: 440, color: colors.content.error },
  });
}

const sheets = { light: sheet(palettes.light), dark: sheet(palettes.dark) };
