// oracle: react=converges
// oracle: default=tn
import { useEffect, useState } from "react";
export function App() {
  const [n, setN] = useState(0);
  const bump = () => setN((x) => x + 1);
  useEffect(() => {
    try {
      if (n > 5) throw bump;
      throw () => {};
    } catch (e: any) {
      e();
    }
  });
  return <div>{n}</div>;
}
