// oracle: react=loop
// A callback ref is handed what `create` returns, after every commit without deps (#496).
import { useImperativeHandle, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  useImperativeHandle((v: object | null) => { if (v) setN((c) => c + 1); }, () => ({}));
  return <i>{n}</i>;
}
