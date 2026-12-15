// oracle: react=loop
// The object a state keeps is also held by a closure unseen code calls, which
// writes it after the store.
import { useEffect, useState } from "react";
import { runNow } from "ext";

export function App() {
  const [n, setN] = useState(0);
  const [box, setBox] = useState<{ v: number } | null>(null);
  useEffect(() => {
    const b = { v: 0 };
    setBox(b);
    runNow(() => {
      b.v = 5;
    });
  }, []);
  useEffect(() => {
    if (box && box.v > 3) setN((x) => x + 1);
  });
  return <div>{n}</div>;
}
