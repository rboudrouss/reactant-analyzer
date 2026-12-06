// @file App.tsx
// oracle: react=converges
// #419: a window listener whose name is a member of a module object
// constant the program does not change (`EVENT.KEYDOWN`) hears `keydown`
// only: the effect's click never runs it.
import { useEffect, useRef, useState } from "react";
import { EVENT } from "./constants";

export function App() {
  const [n, setN] = useState(0);
  const ref = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    const onKey = () => setN((k) => k + 1);
    window.addEventListener(EVENT.KEYDOWN, onKey);
    return () => window.removeEventListener(EVENT.KEYDOWN, onKey);
  }, []);
  useEffect(() => {
    ref.current?.click();
  });
  return <button ref={ref}>{n}</button>;
}

// @file constants.ts
export const EVENT = { KEYDOWN: "keydown", CLICK: "click" };
