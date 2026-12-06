// oracle: react=converges
// #428: `useId()` is a string (React's `mountId` builds it by concatenation),
// so its `.replace()` is the string method, not `Location.replace`: no event
// fires during the render and the listener's counter stays put.
import { useEffect, useId, useState } from "react";

function Chart() {
  const gradient = useId().replace(/:/g, "");
  return (
    <svg>
      <linearGradient id={gradient} />
    </svg>
  );
}

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    const on = () => setN((k) => k + 1);
    window.addEventListener("navigate", on);
    return () => window.removeEventListener("navigate", on);
  }, []);
  return (
    <div>
      <Chart />
      {n}
    </div>
  );
}
