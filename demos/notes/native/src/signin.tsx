import { useAuthActions } from "@convex-dev/auth/react";
import { useConvex } from "convex/react";
import { useContext, useEffect, useState, useSyncExternalStore } from "react";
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
import { ceremonies } from "./passkey";
import { ios, palettes, space, text, useScheme, type Palette } from "./theme";
import { Button, Details, Field } from "./ui";

import { Mosaic as Tiles } from "../../lib/mosaic";
import { decodeCode, explain, type Refused } from "../../lib/passkey";
import { Passkeys, type Signed } from "../../lib/passkeys";

/** Where a sign-in stands: not asked, its passkey sheet open, or refused with why. */
type Phase = { kind: "idle" } | { kind: "asking" } | { kind: "failed"; refused: Refused };

/**
 * The first screen: passkey sign-in (`convex/auth.ts`) beside the mosaic on a screen wider than
 * tall, under it on a phone, low within a thumb's reach. Sign in with passkey opens the system
 * sheet on every passkey for `RP_ID`, the chosen one naming the account; Create account asks a
 * name for a new account's passkey. The sign-in is published to `account`, so a drill's `name:`
 * step creates an account as a tap does.
 */
export function SignInScreen() {
  const window = useWindowDimensions();
  const wide = window.width >= Tiles.wide && window.width > window.height;
  const styles = sheets[useScheme()];
  const insets = useSafeAreaInsets();
  const convex = useConvex();
  const { setSession } = useAuthActions();
  const [passkeys] = useState(() => new Passkeys(convex, ceremonies));
  const [creating, setCreating] = useState(false);
  const [name, setName] = useState("");
  const [phase, setPhase] = useState<Phase>({ kind: "idle" });
  const pending = phase.kind === "asking";
  const failed = phase.kind === "failed" ? phase.refused : null;
  const refused = failed === null ? null : explain(failed);
  useEffect(() => {
    const ask = (signed: Promise<Signed>) => {
      setPhase({ kind: "asking" });
      void signed.then(async (result) => {
        if (result.status === "complete") return setSession(result.tokens);
        setPhase({ kind: "failed", refused: result.userError });
      });
    };
    account.state.write({
      kind: "signedOut",
      pending,
      refused,
      signIn: () => ask(passkeys.signIn()),
      create: (username) => ask(passkeys.create(username)),
    });
  }, [pending, refused, passkeys, setSession]);
  const submit = () => (creating ? account.create(name) : account.signIn());
  const bodies = useContext(Shelf);
  const drilled = useSyncExternalStore(drill.subscribe, drill.get);
  useEffect(() => {
    if (drilled === undefined) return;
    drilled.launch(bodies);
    const subscription = Linking.addEventListener("url", ({ url }) => drilled.follow(url, bodies));
    return () => subscription.remove();
  }, [bodies, drilled]);
  const form = (
    <View style={styles.form}>
      <View style={styles.entry}>
        {creating ? (
          <Field
            accessibilityLabel="Username"
            autoCapitalize="none"
            autoComplete="username"
            autoCorrect={false}
            autoFocus
            onChangeText={setName}
            onSubmitEditing={submit}
            placeholder="Username"
            returnKeyType="go"
            style={[styles.field, refused === null ? null : styles.invalid]}
            textContentType="username"
            value={name}
          />
        ) : null}
        {refused === null ? null : (
          <Text accessibilityRole="alert" style={[text.footnote, styles.refused]}>
            {refused}
          </Text>
        )}
        {failed?.error === "OTHER_ERROR" ? <Details code={decodeCode(failed)} /> : null}
      </View>
      <Button
        busy={pending}
        disabled={creating && name.trim() === ""}
        kind="brand"
        label={creating ? "Create account" : "Sign in with passkey"}
        onPress={submit}
      />
      <Button
        disabled={pending}
        kind="plain"
        label={creating ? "I have a passkey" : "Create account"}
        onPress={() => {
          setCreating(!creating);
          setPhase({ kind: "idle" });
        }}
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
