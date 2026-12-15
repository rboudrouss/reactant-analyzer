// oracle: react=converges
// `useImperativeHandle` with `[]` deps calls `create` at mount only (#496).
import { useImperativeHandle, useRef, useState } from "react";
export function App() {
  const ref = useRef(null);
  const [n, setN] = useState(0);
  useImperativeHandle(ref, () => { setN((c) => c + 1); return {}; }, []);
  return <i>{n}</i>;
}
