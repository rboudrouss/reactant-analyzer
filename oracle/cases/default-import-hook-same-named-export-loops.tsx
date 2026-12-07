// @file App.tsx
// oracle: react=loop
// oracle: default=tp
// oracle: warnUnfollowedHandOvers=tp
// #495: a default-imported hook is the file's default hook (`useOther`,
// whose effect moves the state it depends on), not the same-named export.
import { useState } from "react";
import useThing from "./x";

export function App() {
  const [n, setN] = useState(0);
  useThing(setN, n);
  return <i>{n}</i>;
}
// @file x.ts
import { useEffect } from "react";
export function useThing(set: any, n: number) {
  useEffect(() => {}, [n]);
}
export default function useOther(set: any, n: number) {
  useEffect(() => {
    set(n + 1);
  }, [n]);
}
