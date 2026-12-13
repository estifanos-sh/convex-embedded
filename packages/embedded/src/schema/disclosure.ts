export function root(path: string): string {
  const [top = path] = path.split(".");
  return top;
}
