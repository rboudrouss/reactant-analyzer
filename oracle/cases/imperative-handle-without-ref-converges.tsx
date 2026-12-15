// oracle: react=converges
// Given no ref, React does not call `create` (imperativeHandleEffect).
import { useImperativeHandle, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  useImperativeHandle(undefined, () => { setN((c) => c + 1); return {}; });
  return <i>{n}</i>;
}
