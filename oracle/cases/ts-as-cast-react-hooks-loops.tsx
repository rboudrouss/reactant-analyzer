// oracle: react=loop
// oracle: default=tp
// #520: `useState` and `useEffect` called through `as any` are the hooks.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = (useState as any)(0);
  (useEffect as any)(() => {
    setN((c: number) => c + 1);
  });
  return <i>{n}</i>;
}
