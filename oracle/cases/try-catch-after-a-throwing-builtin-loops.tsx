// oracle: react=loop
// oracle: default=tp
// #522: `JSON.parse` throws after `y` was written; the handler reads the write.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let y: number | null = null;
    try {
      y = 2;
      JSON.parse("{");
    } catch {
      if (y !== null) setN((c) => c + 1);
    }
  });
  return <i>{n}</i>;
}
