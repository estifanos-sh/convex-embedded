import { api } from "$convex/_generated/api";
import { useContext, useEffect, useState } from "react";
import {
  KeyboardAvoidingView,
  Linking,
  StyleSheet,
  Text,
  useWindowDimensions,
  View,
} from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";

import { Shelf } from "./bodies";
import { account, drill } from "./client";
import { Mosaic } from "./mosaic";
import { useSignInWithUsernamePasskey } from "./passkey";
import { ios, palettes, space, text, useScheme, type Palette } from "./theme";
import { Button, Details, Field } from "./ui";

import { Mosaic as Tiles } from "../../lib/mosaic";
import { decodeCode, explain, type Refused } from "../../lib/passkey";

/**
 * The first screen: a username and a passkey (`convex/auth.ts`) beside the mosaic on a screen wider
 * than tall, under it on a phone, low within a thumb's reach. A free username makes an account
 * with a new passkey, a taken one asks for its passkey. The sign-in is published to `account`, so
 * a drill's `name:` step signs in as a tap does.
 */
export function SignInScreen() {
  const window = useWindowDimensions();
  const wide = window.width >= Tiles.wide && window.width > window.height;
  const styles = sheets[useScheme()];
  const insets = useSafeAreaInsets();
  const [name, setName] = useState("");
  const [failed, setFailed] = useState<Refused | null>(null);
  const refused = failed === null ? null : explain(failed);
  const { signIn, pending } = useSignInWithUsernamePasskey(api.auth);
  useEffect(() => {
    account.state.write({
      kind: "signedOut",
      pending,
      refused,
      signIn: (username) => {
        setFailed(null);
        void signIn({ username }).then((result) => {
          if (result.status === "error") setFailed(result.userError);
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
  const form = (
    <View style={styles.form}>
      <View style={styles.entry}>
        <Field
          accessibilityLabel="Username"
          autoCapitalize="none"
          autoComplete="username"
          autoCorrect={false}
          onChangeText={setName}
          onSubmitEditing={submit}
          placeholder="Username"
          returnKeyType="go"
          style={[styles.field, refused === null ? null : styles.invalid]}
          textContentType="username"
          value={name}
        />
        {refused === null ? null : (
          <Text accessibilityRole="alert" style={[text.footnote, styles.refused]}>
            {refused}
          </Text>
        )}
        {failed?.error === "OTHER_ERROR" ? <Details code={decodeCode(failed)} /> : null}
      </View>
      <Button
        busy={pending}
        disabled={name.trim() === ""}
        kind="brand"
        label={pending ? "Waiting for your passkey…" : "Continue with passkey"}
        onPress={submit}
      />
    </View>
  );
  const edges = { paddingTop: insets.top, paddingBottom: insets.bottom };
  return (
    <KeyboardAvoidingView behavior={ios ? "padding" : "height"} style={styles.screen}>
      {wide ? (
        <View style={[styles.beside, edges]}>
          <View style={styles.left}>{form}</View>
          <View style={styles.right}>
            <Mosaic radius={22} tile={Tiles.tile.wide} />
          </View>
        </View>
      ) : (
        <View style={[styles.stacked, edges]}>
          <View style={styles.panel}>
            <Mosaic radius={28} tile={Tiles.tile.phone} />
          </View>
          <View style={styles.low}>{form}</View>
        </View>
      )}
    </KeyboardAvoidingView>
  );
}

function sheet(colors: Palette) {
  return StyleSheet.create({
    screen: { flex: 1, backgroundColor: colors.background.primary },
    stacked: { flex: 1 },
    panel: { flex: 1, marginHorizontal: space.md },
    low: {
      alignItems: "center",
      paddingHorizontal: space.xxl,
      paddingTop: 28,
      paddingBottom: space.xl,
    },
    beside: { flex: 1, flexDirection: "row" },
    left: {
      width: "44%",
      alignItems: "center",
      justifyContent: "center",
      paddingHorizontal: space.xxl,
    },
    right: { flex: 1, paddingVertical: space.lg, paddingRight: space.lg },
    form: { width: "100%", maxWidth: 380, gap: space.lg },
    entry: { gap: space.sm },
    field: ios
      ? {
          backgroundColor: colors.background.secondary,
          borderWidth: StyleSheet.hairlineWidth,
          borderColor: colors.line.standard,
        }
      : {},
    invalid: { borderColor: colors.content.error },
    refused: { paddingHorizontal: ios ? space.xs : space.lg, color: colors.content.error },
  });
}

const sheets = { light: sheet(palettes.light), dark: sheet(palettes.dark) };
