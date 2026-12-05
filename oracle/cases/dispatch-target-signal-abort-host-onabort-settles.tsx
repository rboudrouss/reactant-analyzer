// oracle: react=converges
// #428: an `AbortController`'s `abort()` fires `abort` at its signal, which
// is no node: React's `onAbort` on a video, listening at the root
// container, never hears it.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    new AbortController().abort();
  });
  return <video onAbort={() => setN(n + 1)}>{n}</video>;
}
