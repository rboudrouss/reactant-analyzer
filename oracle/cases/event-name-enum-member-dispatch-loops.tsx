// @file App.tsx
// oracle: react=loop
// #419: the same listener, and an effect with no deps that dispatches the
// enum's `keydown` at the window: the listener counts the state up at every
// commit.
import { useEffect, useState } from "react";
import { EVENT } from "./constants";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    const onKey = () => setN((k) => k + 1);
    window.addEventListener(EVENT.KEYDOWN, onKey);
    return () => window.removeEventListener(EVENT.KEYDOWN, onKey);
  }, []);
  useEffect(() => {
    window.dispatchEvent(new window.KeyboardEvent(EVENT.KEYDOWN));
  });
  return <i>{n}</i>;
}

// @file constants.ts
export enum EVENT {
  KEYDOWN = "keydown",
  CLICK = "click",
}
