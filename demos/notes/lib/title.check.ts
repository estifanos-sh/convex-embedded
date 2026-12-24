import { rebase } from "./title.ts";

/**
 * Drawn cases of `rebase`, run with `node demos/notes/lib/title.check.ts`. From a random base of
 * distinct characters two writers each make one edit, the other's already applied; mine lands
 * serially. Every character mine removed that theirs did not touch is gone, every character
 * neither removed stays, and both insertions are present. Then the other writer makes two changes,
 * one after the other, and mine types one letter: it stands after every character left that it was
 * typed after, and before every one it was typed before.
 */
class Draws {
  #seed = 0x2545f491;

  next(bound: number): number {
    this.#seed = (Math.imul(this.#seed, 1664525) + 1013904223) >>> 0;
    return (this.#seed >>> 8) % bound;
  }
}
const draws = new Draws();
const draw = (bound: number): number => draws.next(bound);

type Change = { start: number; end: number; inserted: string };
const change = (length: number, first: number): Change => {
  const start = draw(length + 1);
  const end = start + draw(length - start + 1);
  const inserted = Array.from({ length: draw(4) }, (_, at) => String.fromCharCode(first + at)).join(
    "",
  );
  return { start, end, inserted };
};

const apply = (base: readonly string[], edit: Change): string =>
  base.slice(0, edit.start).join("") + edit.inserted + base.slice(edit.end).join("");

/** Prints the first five failed cases of a law. */
const shown = (failed: number, found: object): void => {
  if (failed <= 5) console.error(JSON.stringify(found));
};

const cases = 50000;
let failures = 0;
for (let round = 0; round < cases; round++) {
  const base = Array.from({ length: draw(9) }, (_, at) => String.fromCharCode(0x30 + at));
  const mine = change(base.length, 0x41);
  const theirs = change(base.length, 0x61);
  const result = rebase(apply(base, theirs), base.join(""), apply(base, mine));
  const problems: string[] = [];
  base.forEach((scalar, at) => {
    const mineRemoved = at >= mine.start && at < mine.end;
    const theirsRemoved = at >= theirs.start && at < theirs.end;
    const present = result.includes(scalar);
    if (mineRemoved && present && !theirsRemoved) problems.push(`${scalar} survived`);
    if (!mineRemoved && !theirsRemoved && !present) problems.push(`${scalar} lost`);
  });
  for (const scalar of mine.inserted + theirs.inserted)
    if (!result.includes(scalar)) problems.push(`${scalar} missing`);
  if (problems.length > 0)
    shown(++failures, { base: base.join(""), mine, theirs, result, problems });
}
let misplaced = 0;
for (let round = 0; round < cases; round++) {
  const base = Array.from({ length: 4 + draw(8) }, (_, at) => String.fromCharCode(0x30 + at));
  const at = draw(base.length + 1);
  const next = apply(base, { start: at, end: at, inserted: "X" });
  let current = base.join("");
  for (const inserted of ["a", "b"]) {
    const start = draw(current.length + 1);
    current = apply(Array.from(current), {
      start,
      end: Math.min(current.length, start + draw(2)),
      inserted,
    });
  }
  const result = rebase(current, base.join(""), next);
  const typed = result.indexOf("X");
  const wrong = base.filter((scalar, stood) => {
    const stands = result.indexOf(scalar);
    return stands !== -1 && stands < typed !== stood < at;
  });
  if (wrong.length > 0) shown(++misplaced, { base: base.join(""), next, current, result, wrong });
}
console.log(
  `${cases} cases, ${failures} failed; ${cases} beside two changes, ${misplaced} misplaced`,
);
const gates: [string, boolean][] = [
  [
    "a title edit beside another writer's one keeps what both typed and removes only what each removed",
    failures === 0,
  ],
  [
    "a letter typed beside two changes of another writer stands between the characters it was typed between",
    misplaced === 0,
  ],
];
for (const [gate, pass] of gates) console.log(`gate ${JSON.stringify({ gate, pass })}`);
process.exitCode = failures === 0 && misplaced === 0 ? 0 : 1;
