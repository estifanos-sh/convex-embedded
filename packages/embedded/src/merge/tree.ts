export function buildTree<Node>(
  roots: readonly Node[],
  id: (node: Node) => string,
  childrenOf: (node: Node) => readonly Node[],
  value: (node: Node) => unknown,
): unknown[] {
  const children = new Map<string, readonly Node[]>();
  const built = new Map<string, unknown>();
  const pending = roots.map((node) => ({ node, expanded: false })).reverse();
  while (pending.length > 0) {
    const step = pending.pop()!;
    const key = id(step.node);
    if (!step.expanded) {
      const nodeChildren = childrenOf(step.node);
      children.set(key, nodeChildren);
      pending.push({ node: step.node, expanded: true });
      for (let index = nodeChildren.length - 1; index >= 0; index -= 1) {
        pending.push({ node: nodeChildren[index]!, expanded: false });
      }
      continue;
    }
    built.set(key, {
      id: key,
      value: value(step.node),
      children: children.get(key)!.map((child) => built.get(id(child))),
    });
  }
  return roots.map((node) => built.get(id(node)));
}
