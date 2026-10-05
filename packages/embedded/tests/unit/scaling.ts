import { expect, test } from "vitest";

import { Scaling, type Shape } from "../testkit/scaling";

/**
 * The scaling law's own laws, as `crates/testkit/tests/scaling.rs` states them in Rust: a path
 * whose counted work grows as its dimension allows passes, one that grows faster fails and names
 * the dimension and the counter, and each run is the drawn shape and then that shape with exactly
 * one dimension multiplied.
 */

const size = (shape: Shape, name: string) => shape[name] ?? 0;

test("a path that grows as its dimension allows passes", async () => {
  await new Scaling([Scaling.linear("rows", 1, 100)]).run(12, (shape) => ({
    work: 3 * size(shape, "rows"),
  }));
  await new Scaling([Scaling.flat("rows", 1, 100)], { slack: { work: 3 } }).run(12, (shape) => ({
    work: Math.floor(100 * Math.log2(size(shape, "rows") + 2)),
  }));
  await new Scaling([Scaling.constant("rows", 1, 100)]).run(12, () => ({ work: 7 }));
});

test("a quadratic path fails a linear law, naming its dimension and counter", async () => {
  const scaling = new Scaling([Scaling.constant("held", 1, 4), Scaling.linear("rows", 1, 100)]);
  await expect(scaling.run(12, (shape) => ({ reads: size(shape, "rows") ** 2 }))).rejects.toThrow(
    /reads grew .* when rows went/,
  );
});

test("a linear path fails a flat law, and a logarithmic one a constant law", async () => {
  await expect(
    new Scaling([Scaling.flat("rows", 1, 100)]).run(12, (shape) => ({
      work: size(shape, "rows"),
    })),
  ).rejects.toThrow(/work grew/);
  await expect(
    new Scaling([Scaling.constant("rows", 2, 100)]).run(12, (shape) => ({
      work: Math.floor(Math.log2(size(shape, "rows"))),
    })),
  ).rejects.toThrow(/work grew/);
});

test("slack covers a fixed amount by the counter's name or its last word", async () => {
  const grows = (shape: Shape) => ({
    "read bytes": 100 + Math.min(size(shape, "rows"), 2),
    "write bytes": 100,
  });
  const law = (slack: Record<string, number>) =>
    new Scaling([Scaling.constant("rows", 1, 1)], { slack });
  await expect(law({}).run(12, grows)).rejects.toThrow(/read bytes grew/);
  await law({ bytes: 20 }).run(12, grows);
  await expect(law({ bytes: 20, "read bytes": 0 }).run(12, grows)).rejects.toThrow(
    /read bytes grew/,
  );
});

test("a steady counter holds level whatever dimension grows", async () => {
  const measure = (shape: Shape) => ({ total: size(shape, "rows"), "per row": 4 });
  await new Scaling([Scaling.linear("rows", 1, 100)], { steady: ["row"] }).run(12, measure);
  await expect(
    new Scaling([Scaling.linear("rows", 1, 100)], { steady: ["total"] }).run(12, measure),
  ).rejects.toThrow(/total grew/);
});

test("each case measures the drawn shape, then one dimension multiplied", async () => {
  const shapes: Shape[] = [];
  await new Scaling([Scaling.linear("rows", 1, 9), Scaling.linear("width", 1, 9)], {
    factor: 16,
  }).run(12, (shape) => {
    shapes.push(shape);
    return { work: size(shape, "rows") * size(shape, "width") };
  });
  expect(shapes.length).toBeGreaterThan(0);
  for (let at = 0; at < shapes.length; at += 2) {
    const base = shapes[at];
    const grown = shapes[at + 1];
    if (base === undefined || grown === undefined) return expect.unreachable("a pair of shapes");
    const multiplied = ["rows", "width"].filter((name) => size(grown, name) !== size(base, name));
    expect(multiplied).toHaveLength(1);
    const [name = ""] = multiplied;
    expect(size(grown, name)).toBe(16 * size(base, name));
    expect(size(base, name)).toBeLessThanOrEqual(9);
  }
});

test("a scaled run that drops a counter fails", async () => {
  await expect(
    new Scaling([Scaling.linear("rows", 1, 9)]).run(12, (shape): Record<string, number> =>
      size(shape, "rows") > 9 ? {} : { work: 1 },
    ),
  ).rejects.toThrow(/counted work/);
});

test("a counter only the scaled run counts grows from nothing", async () => {
  const appears = (shape: Shape) => ({
    calls: 3,
    ...(size(shape, "rows") > 9 ? { scans: 1 } : {}),
  });
  await expect(new Scaling([Scaling.linear("rows", 1, 9)]).run(12, appears)).rejects.toThrow(
    /scans counted 1/,
  );
  await new Scaling([Scaling.linear("rows", 1, 9)], { slack: { scans: 1 } }).run(12, appears);
});

/**
 * From one to ten, a flat dimension allows `log(12) / log(3)`, about 2.26 times, and a linear one
 * ten times that.
 */
test("a dimension allows its growth times the logarithm and no more", async () => {
  const grows = (base: number, scaled: number) => (shape: Shape) => ({
    work: size(shape, "rows") > 1 ? scaled : base,
  });
  const law = (dimension: ReturnType<typeof Scaling.flat>) => new Scaling([dimension]);
  await law(Scaling.flat("rows", 1, 1)).run(12, grows(100, 226));
  await expect(law(Scaling.flat("rows", 1, 1)).run(12, grows(100, 227))).rejects.toThrow();
  await law(Scaling.linear("rows", 1, 1)).run(12, grows(100, 2_261));
  await expect(law(Scaling.linear("rows", 1, 1)).run(12, grows(100, 2_263))).rejects.toThrow();
  await law(Scaling.constant("rows", 1, 1)).run(12, grows(100, 100));
  await expect(law(Scaling.constant("rows", 1, 1)).run(12, grows(100, 101))).rejects.toThrow();
});
