import { ActionSheetIOS, Alert } from "react-native";

import type { Meaning } from "./icon";
import { ios } from "./theme";

import { Signal } from "../../lib/signal";

/** One action of a menu. */
export interface Choice {
  readonly label: string;
  readonly glyph?: Meaning;
  readonly destructive?: boolean;
  readonly run: () => void;
}

/** A question answered by typing: what it asks, and the action that takes the answer. */
export interface Question {
  readonly title: string;
  readonly message?: string;
  /** The field's hint where the platform's dialog shows one (Android). */
  readonly placeholder?: string;
  readonly action: string;
  readonly answer: (text: string) => void;
}

/** What the Android host draws: a menu sheet or a question dialog. */
export type Shown =
  | {
      readonly kind: "menu";
      readonly title?: string;
      readonly message?: string;
      readonly choices: readonly Choice[];
    }
  | { readonly kind: "question"; readonly question: Question };

/**
 * Menus and questions as each platform asks them: iOS's action sheet and alert prompt, and on
 * Android a Material bottom sheet and dialog the host (`host.tsx`) draws from `shown`.
 */
export class Menus {
  readonly shown = new Signal<Shown | null>(null);

  show(title: string | undefined, choices: readonly Choice[], message?: string): void {
    if (!ios) {
      this.shown.write({ kind: "menu", title, message, choices });
      return;
    }
    const destructive = choices.flatMap((choice, at) => (choice.destructive === true ? [at] : []));
    ActionSheetIOS.showActionSheetWithOptions(
      {
        title,
        message,
        options: [...choices.map((choice) => choice.label), "Cancel"],
        cancelButtonIndex: choices.length,
        destructiveButtonIndex: destructive,
      },
      (at) => choices[at]?.run(),
    );
  }

  ask(question: Question): void {
    if (!ios) {
      this.shown.write({ kind: "question", question });
      return;
    }
    Alert.prompt(
      question.title,
      question.message,
      [
        { text: "Cancel", style: "cancel" },
        { text: question.action, onPress: (text) => question.answer(text ?? "") },
      ],
      "plain-text",
    );
  }

  /** Asks before an action that cannot be undone. */
  confirm(title: string, message: string, action: string, run: () => void): void {
    Alert.alert(title, message, [
      { text: "Cancel", style: "cancel" },
      { text: action, style: "destructive", onPress: run },
    ]);
  }

  dismiss(): void {
    this.shown.write(null);
  }
}
