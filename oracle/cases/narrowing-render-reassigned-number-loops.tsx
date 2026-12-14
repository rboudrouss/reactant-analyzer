// oracle: react=loop
// oracle: default=tp
// S72b: the render tests `y`, reassigns it and tests it again before a
// write of its own state: both tests hold, so every render writes a new
// count and React stops with "Too many re-renders". The value at the end of
// the body (`2`) is no value of `y` at the first test.
import { useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  let y = (window as any).__v ?? true ? 1 : 0;
  if (y === 1) {
    y = 2;
    if (y === 2) setN(n + 1);
  }
  return <i>{n}</i>;
}
