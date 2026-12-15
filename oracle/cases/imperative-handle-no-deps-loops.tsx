// oracle: react=loop
// `useImperativeHandle` with no deps calls `create` after every commit (#496).
import { useImperativeHandle, useRef, useState } from "react";
export function App() {
  const ref = useRef(null);
  const [n, setN] = useState(0);
  useImperativeHandle(ref, () => { setN((c) => c + 1); return {}; });
  return <i>{n}</i>;
}
