// oracle: react=converges
// `startTransition` is one function for the life of the component, so an effect on it runs once (#496).
import { useEffect, useState, useTransition } from "react";
export function App() {
  const [p, start] = useTransition();
  const [n, setN] = useState(0);
  useEffect(() => { setN((c) => c + 1); start(() => {}); }, [start]);
  return <i>{n}{String(p)}</i>;
}
