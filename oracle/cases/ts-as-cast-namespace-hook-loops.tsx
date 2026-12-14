// oracle: react=loop
// oracle: default=tp
// #520: `(React as any).useEffect` is `React.useEffect`.
import React from "react";

export function App() {
  const [n, setN] = React.useState(0);
  (React as any).useEffect(() => {
    setN((c: number) => c + 1);
  });
  return <i>{n}</i>;
}
