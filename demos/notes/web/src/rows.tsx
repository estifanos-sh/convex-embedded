import {
  useLayoutEffect,
  useRef,
  useState,
  type ReactElement,
  type ReactNode,
  type RefObject,
} from "react";

import { PAGE } from "../../lib/workspace";

/** The rows of a list mounted at once: the first to the last before `end`. */
type Window = { readonly start: number; readonly end: number };

/**
 * A long list mounted a window at a time, as the iOS app's table, the Android app's lazy column and
 * the React Native app's flat list are: only the rows in view of `scroller`, and a screen of them
 * either side, so a change reconciles the rows shown, never every row loaded (principles.Cost).
 * `items` is the in-order prefix the list has loaded (principles.Deterministic); the rows not
 * mounted keep their space at the height the first mounted row measures, so the scrollbar spans the
 * whole prefix and the list's end, where it reads its next page, stays at the end.
 */
export function Rows<Item>(props: {
  items: readonly Item[];
  scroller: RefObject<HTMLElement | null>;
  id: (item: Item) => string;
  row: (item: Item) => ReactNode;
}): ReactElement {
  const head = useRef<HTMLDivElement>(null);
  const [height, setHeight] = useState<number | undefined>(undefined);
  const [shown, setShown] = useState<Window>({ start: 0, end: 0 });
  const count = props.items.length;
  // Until a row has measured, the first page the list asked for is mounted, so the first paint is
  // the list.
  const window =
    height === undefined ? { start: 0, end: Math.min(count, PAGE) } : clamp(shown, count);

  useLayoutEffect(() => {
    const row = head.current?.nextElementSibling;
    if (!(row instanceof HTMLElement) || row.dataset.row === undefined) return;
    const measured = row.getBoundingClientRect().height;
    if (measured > 0 && measured !== height) setHeight(measured);
  });

  useLayoutEffect(() => {
    const scroller = props.scroller.current;
    const top = head.current;
    if (scroller === null || top === null || height === undefined) return;
    const place = (): void => {
      const into = scroller.getBoundingClientRect().top - top.getBoundingClientRect().top;
      const screen = Math.ceil(scroller.clientHeight / height);
      const first = Math.max(0, Math.floor(into / height) - screen);
      const next = { start: first, end: first + 3 * screen };
      setShown((now) => (now.start === next.start && now.end === next.end ? now : next));
    };
    place();
    scroller.addEventListener("scroll", place, { passive: true });
    const resized = new ResizeObserver(place);
    resized.observe(scroller);
    return () => {
      scroller.removeEventListener("scroll", place);
      resized.disconnect();
    };
  }, [props.scroller, height]);

  const above = height === undefined ? 0 : window.start * height;
  const below = height === undefined ? 0 : (count - window.end) * height;
  return (
    <>
      <div ref={head} aria-hidden style={{ height: above, flexShrink: 0 }} />
      {props.items.slice(window.start, window.end).map((item) => (
        <div key={props.id(item)} data-row="">
          {props.row(item)}
        </div>
      ))}
      <div aria-hidden style={{ height: below, flexShrink: 0 }} />
    </>
  );
}

function clamp(window: Window, count: number): Window {
  return { start: Math.min(window.start, count), end: Math.min(window.end, count) };
}
