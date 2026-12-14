// oracle: react=converges
// #523: `z` is 0, the value before the update; the test is false.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let y = 0;
    const z = y++;
    if (z === 1) setN((c) => c + 1);
  });
  return <i>{n}</i>;
}
