export function countScalars(text: string): number {
  let n = 0;
  for (let at = 0; at < text.length; at++) {
    const unit = text.charCodeAt(at);
    if (unit < 0xd800 || unit > 0xdbff) n += 1;
  }
  return n;
}

export function scalarUnit(text: string, at: number): number {
  let index = 0;
  for (let n = 0; n < at && index < text.length; n++) {
    const unit = text.charCodeAt(index);
    index += unit >= 0xd800 && unit <= 0xdbff && index + 1 < text.length ? 2 : 1;
  }
  return index;
}

export function compareScalars(a: string, b: string): number {
  let x = 0;
  let y = 0;
  while (x < a.length && y < b.length) {
    const p = a.codePointAt(x) ?? 0;
    const q = b.codePointAt(y) ?? 0;
    if (p !== q) return p < q ? -1 : 1;
    x += p > 0xffff ? 2 : 1;
    y += q > 0xffff ? 2 : 1;
  }
  return (x < a.length ? 1 : 0) - (y < b.length ? 1 : 0);
}
