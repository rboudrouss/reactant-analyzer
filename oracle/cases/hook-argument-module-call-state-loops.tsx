// oracle: react=loop
import { useEffect, useState } from "react";
const box = (go: () => void) => ({ go });
export function App() {
  const [n, setN] = useState(0);
  const [held] = useState(box(() => setN((x) => x + 1)));
  useEffect(() => {
    held.go();
  });
  return <div>{n}</div>;
}
