// oracle: react=loop
import { useEffect, useState } from "react";
const raise = (v: unknown) => {
  throw v;
};
export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    try {
      raise(() => setN((x) => x + 1));
    } catch (e: any) {
      e();
    }
  });
  return <div>{n}</div>;
}
