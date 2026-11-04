/** What a fold walks, counted: `crates/sequence/src/fold/mod.rs` counts the same. */
export class Work {
  compares = 0;
  steps = 0;
  passed = 0;
  walked = 0;
  undone = 0;
  redone = 0;
  replayed = 0;
  climbed = 0;

  get counters(): readonly number[] {
    return [
      this.compares,
      this.steps,
      this.passed,
      this.walked,
      this.undone,
      this.redone,
      this.replayed,
      this.climbed,
    ];
  }
}
