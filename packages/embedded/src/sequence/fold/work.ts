export class Work {
  compares = 0;
  steps = 0;
  passed = 0;
  walked = 0;
  undone = 0;
  redone = 0;
  replayed = 0;
  climbed = 0;
  sought = 0;
  corrected = 0;
  rendered = 0;
  excluded = 0;
  reheld = 0;
  reseated = 0;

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
      this.sought,
      this.corrected,
      this.rendered,
      this.excluded,
      this.reheld,
      this.reseated,
    ];
  }
}
