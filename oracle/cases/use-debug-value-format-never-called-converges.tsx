// oracle: react=converges
// React never calls `useDebugValue`'s format function outside DevTools (#496).
import { useDebugValue, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  useDebugValue(n, () => { setN((c) => c + 1); return "x"; });
  return <i>{n}</i>;
}
