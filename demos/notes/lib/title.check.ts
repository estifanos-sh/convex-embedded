import { rebase } from "./title.ts";

/**
 * Drawn cases of `rebase`, run with `node demos/notes/lib/title.check.ts`. From a random base of
 * distinct characters two writers each make one edit, the other's already applied; mine lands
 * serially. Every character mine removed that theirs did not touch is gone, every character
 * neither removed stays, and both insertions are present.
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
  if (problems.length > 0 && failures++ < 5)
    console.error(JSON.stringify({ base: base.join(""), mine, theirs, result, problems }));
}
console.log(`${cases} cases, ${failures} failed`);
process.exitCode = failures === 0 ? 0 : 1;
