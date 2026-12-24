/**
 * `sweep [kind] [axis]`: the deployment's growth sweep ({@link Growth.sweep}) over every kind and
 * axis, or over the one named, each failure printed with the line that replays it. `sweep
 * list:fields` and `sweep tree:fields` are the items axis of a list and a tree whose items declare
 * a collaborative kind; `sweep answered`, `sweep list judged`, `sweep labels`, `sweep jotted`, `sweep forged`, `sweep kept`, `sweep rooted`, `sweep hosted`, `sweep bundled`, `sweep ended`, `sweep nested`, `sweep chunked`, `sweep echoed`, `sweep argued`, `sweep spanned` and `sweep disclosed` the calls of the
 * whole push path ({@link Replay}), `sweep sourced` a unit's render over many sources, `sweep viewed` a hosted run's view of a field not started, `sweep absorbed` the copies a hosted merge makes of the rows it reads, `sweep allocated` the bytes it allocates a row beside plain Convex's same walk, `sweep owed` a push's reserve over a row's held fields, `sweep stamped` a revision's first read of a row its run inserted, `sweep refusals` Home's card and its dismiss beside 1 and 10,000 refusals on one page, `sweep retired` the re-key maps a hosted text's fold retires, `sweep packed` the ids a hosted read decodes and the bytes it writes for a row's refs, `sweep derived` the digests and refs a hosted read derives for rows its answer withholds, `sweep unitised` the units a hosted read decodes and encodes to answer a room's rows, `sweep walked` the shapes a hosted read's handler returns its rows in, `sweep identified` the texts a hosted read seals past its rows' own, `sweep marked` the reads an insert skips behind its writer's marks and what each would find, `sweep roomed` a push of several records with less room than they take, `sweep passed` a push's records sharing one nested call and one crossing, and drawn sequences pushed one a call and whole, `sweep listed` the JSON a call's lists cross, and `sweep receipted` an ended writer's slot and amends and a resend's refused fields; each covers what the sweep's one line a row would hide.
 */
import { AXES, Growth, KINDS, type Red } from "./growth";
import { FIELDED } from "./fielded";

const [kind, axis] = process.argv.slice(2);
const say = (line: string): void => {
  process.stdout.write(`${line}\n`);
};
let red = 0;
const found = (each: Red): void => {
  red += 1;
  say(Growth.line(each));
};

if (kind === "listed") {
  process.exitCode = Growth.listed(say).failed === 0 ? 0 : 1;
} else if (kind === "stamping") {
  process.exitCode = (await Growth.stamping(say)).failed === 0 ? 0 : 1;
} else if (kind === "unnamed") {
  process.exitCode = (await Growth.unnamed(say)).failed === 0 ? 0 : 1;
} else if (kind === "placed") {
  process.exitCode = (await Growth.placed(say)).failed === 0 ? 0 : 1;
} else if (kind === "derived") {
  process.exitCode = (await Growth.derived(say)).failed === 0 ? 0 : 1;
} else if (kind === "unitised") {
  process.exitCode = (await Growth.unitised(say)).failed === 0 ? 0 : 1;
} else if (kind === "walked") {
  process.exitCode = (await Growth.walked(say)).failed === 0 ? 0 : 1;
} else if (kind === "identified") {
  process.exitCode = (await Growth.identified(say)).failed === 0 ? 0 : 1;
} else if (kind === "packed") {
  process.exitCode = Growth.packed(say).failed === 0 ? 0 : 1;
} else if (kind === "handed") {
  process.exitCode = (await Growth.handed(say)).failed === 0 ? 0 : 1;
} else if (kind === "numbered") {
  process.exitCode = (await Growth.numbered(say)).failed === 0 ? 0 : 1;
} else if (kind === "refiled") {
  process.exitCode = (await Growth.refiled(say)).failed === 0 ? 0 : 1;
} else if (kind === "marked") {
  process.exitCode = (await Growth.marked(say)).failed === 0 ? 0 : 1;
} else if (kind === "roomed") {
  process.exitCode = (await Growth.roomed(say)).failed === 0 ? 0 : 1;
} else if (kind === "passed") {
  process.exitCode = (await Growth.passed(say)).failed === 0 ? 0 : 1;
} else if (kind === "claimed") {
  process.exitCode = (await Growth.claimed(say)).failed === 0 ? 0 : 1;
} else if (kind === "framed") {
  process.exitCode = (await Growth.framed(say)).failed === 0 ? 0 : 1;
} else if (kind === "refusals") {
  process.exitCode = (await Growth.refusals(say)).failed === 0 ? 0 : 1;
} else if (kind === "taken") {
  process.exitCode = (await Growth.taken(say)).failed === 0 ? 0 : 1;
} else if (kind === "stood") {
  process.exitCode = (await Growth.stood(say)).failed === 0 ? 0 : 1;
} else if (kind === "narrowed") {
  process.exitCode = (await Growth.narrowed(say)).failed === 0 ? 0 : 1;
} else if (kind === "unsettled") {
  process.exitCode = (await Growth.unsettled(say)).failed === 0 ? 0 : 1;
} else if (kind === "buried") {
  process.exitCode = (await Growth.buried(say)).failed === 0 ? 0 : 1;
} else if (kind === "typed") {
  process.exitCode = (await Growth.typed(say)).failed === 0 ? 0 : 1;
} else if (kind === "itemized") {
  process.exitCode = (await Growth.itemized(say)).failed === 0 ? 0 : 1;
} else if (kind === "under") {
  process.exitCode = (await Growth.under(say)).failed === 0 ? 0 : 1;
} else if (kind === "filled") {
  process.exitCode = (await Growth.filled(say)).failed === 0 ? 0 : 1;
} else if (kind === "unowned") {
  process.exitCode = (await Growth.unowned(say)).failed === 0 ? 0 : 1;
} else if (kind === "respaced") {
  process.exitCode = (await Growth.respaced(say)).failed === 0 ? 0 : 1;
} else if (kind === "resumed") {
  process.exitCode = (await Growth.resumed(say)).failed === 0 ? 0 : 1;
} else if (kind === "amended") {
  process.exitCode = (await Growth.amended(say)).failed === 0 ? 0 : 1;
} else if (kind === "idled") {
  process.exitCode = (await Growth.idled(say)).failed === 0 ? 0 : 1;
} else if (kind === "receipted") {
  process.exitCode = (await Growth.receipted(found, say)).failed === 0 ? 0 : 1;
} else if (kind === "stamped") {
  process.exitCode = (await Growth.stamped(say)).failed === 0 ? 0 : 1;
} else if (kind === "owed") {
  const owed = await Growth.owed(found);
  say(
    `growth: deployment held fields a row (push owe): sized ${owed.small} -> ${owed.big} B, ${owed.growth.toFixed(2)}x a field`,
  );
  const unwritten = await Growth.unwritten(found);
  say(
    `growth: deployment held fields a row (written read): copied ${unwritten.small} -> ${unwritten.big}, ${unwritten.growth.toFixed(2)}x a field`,
  );
  process.exitCode = red === 0 ? 0 : 1;
} else if (kind === "viewed") {
  process.exitCode = Growth.viewed(found, say).failed === 0 ? 0 : 1;
} else if (kind === "checked") {
  process.exitCode = (await Growth.checked(say)).failed === 0 ? 0 : 1;
} else if (kind === "allocated") {
  process.exitCode = (await Growth.allocated(say)).failed === 0 ? 0 : 1;
} else if (kind === "absorbed") {
  process.exitCode = (await Growth.absorbed(found, say)).failed === 0 ? 0 : 1;
} else if (kind === "stored") {
  process.exitCode = Growth.stored(found, say).failed === 0 ? 0 : 1;
} else if (kind === "sourced") {
  const { failed } = Growth.sourced(found, say);
  process.exitCode = red + failed === 0 ? 0 : 1;
} else if (FIELDED.some(([name]) => kind === name)) {
  const { failed } = await Growth.fielded(found, say);
  process.exitCode = red + failed === 0 ? 0 : 1;
} else if (
  kind === "answered" ||
  axis === "judged" ||
  kind === "labels" ||
  kind === "jotted" ||
  kind === "forged" ||
  kind === "kept" ||
  kind === "rooted" ||
  kind === "hosted" ||
  kind === "bundled" ||
  kind === "ended" ||
  kind === "nested" ||
  kind === "chunked" ||
  kind === "echoed" ||
  kind === "argued" ||
  kind === "spanned" ||
  kind === "disclosed" ||
  kind === "tallied" ||
  kind === "retired"
) {
  const run =
    kind === "labels"
      ? Growth.labels
      : kind === "jotted"
        ? Growth.jotted
        : kind === "forged"
          ? Growth.forged
          : kind === "kept"
            ? Growth.kept
            : kind === "rooted"
              ? Growth.rooted
              : kind === "hosted"
                ? Growth.hosted
                : kind === "bundled"
                  ? Growth.bundled
                  : kind === "ended"
                    ? Growth.ended
                    : kind === "chunked"
                      ? Growth.chunked
                      : kind === "echoed"
                        ? Growth.echoed
                        : kind === "argued"
                          ? Growth.argued
                          : kind === "spanned"
                            ? Growth.spanned
                            : kind === "disclosed"
                              ? Growth.disclosed
                              : kind === "tallied"
                                ? Growth.tallied
                                : kind === "retired"
                                  ? Growth.retired
                                  : kind === "nested"
                                    ? Growth.nested
                                    : axis === "judged"
                                      ? Growth.judged
                                      : Growth.answered;
  const { failed } = await run(found, say);
  process.exitCode = red + failed === 0 ? 0 : 1;
} else {
  const kinds = KINDS.filter((each) => kind === undefined || kind === each);
  const axes = AXES.map(([each]) => each).filter((each) => axis === undefined || axis === each);
  process.exitCode = (await Growth.sweep(kinds, axes, say)) ? 0 : 1;
}
