export type TreeNode<Value> = {
  readonly id: string;
  readonly value: Value;
  readonly children: readonly TreeNode<Value>[];
};

/** Nodes as a forest, built bottom-up without recursion so a deep tree cannot overflow the stack. */
export function buildTree<Node, Value>(
  roots: readonly Node[],
  id: (node: Node) => string,
  branches: (node: Node) => readonly Node[],
  value: (node: Node) => Value,
): TreeNode<Value>[] {
  const built = new Map<string, TreeNode<Value>>();
  const node = (key: string): TreeNode<Value> => {
    const found = built.get(key);
    if (found === undefined) throw new Error(`tree node ${key} was never built`);
    return found;
  };
  const pending: { node: Node; branches?: readonly Node[] }[] = roots
    .map((node) => ({ node }))
    .reverse();
  for (let step = pending.pop(); step !== undefined; step = pending.pop()) {
    if (step.branches === undefined) {
      const found = branches(step.node);
      pending.push({ node: step.node, branches: found });
      for (const child of found.toReversed()) pending.push({ node: child });
      continue;
    }
    built.set(id(step.node), {
      id: id(step.node),
      value: value(step.node),
      children: step.branches.map((child) => node(id(child))),
    });
  }
  return roots.map((root) => node(id(root)));
}
