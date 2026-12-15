// oracle: react=loop
import { useEffect, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    try {
      throw { go: () => setN((x) => x + 1) };
    } catch (e: any) {
      e.go();
    }
  });
  return <div>{n}</div>;
}
