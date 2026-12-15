// oracle: react=loop
import { useEffect, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    try {
      try {
        throw () => setN((x) => x + 1);
      } catch (inner) {
        throw inner;
      } finally {
      }
    } catch (e: any) {
      e();
    }
  });
  return <div>{n}</div>;
}
