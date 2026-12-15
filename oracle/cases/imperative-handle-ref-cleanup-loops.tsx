// oracle: react=loop
// React runs the cleanup a callback ref returned in place of a call with null (#496).
import { useEffect, useImperativeHandle, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  useEffect(() => { setN(1); }, []);
  useImperativeHandle(() => () => { setN((c) => c + 1); }, () => ({}));
  return <i>{n}</i>;
}
