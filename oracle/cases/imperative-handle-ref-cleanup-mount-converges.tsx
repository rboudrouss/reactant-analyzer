// oracle: react=converges
// With constant deps the cleanup a callback ref returned waits for the unmount (#496).
import { useCallback, useImperativeHandle, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  const ref = useCallback(() => () => { setN((c) => c + 1); }, []);
  useImperativeHandle(ref, () => ({}), []);
  return <i>{n}</i>;
}
