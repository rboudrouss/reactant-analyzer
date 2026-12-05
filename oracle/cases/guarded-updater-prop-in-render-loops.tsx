// oracle: react=loop
// #455. The updater is a prop: React calls it and stores 0, so the child's
// `!s` stays true.
import { useState } from "react";

function Child({ reset }: { reset: (p: number) => number }) {
  const [s, setS] = useState(0);
  if (!s) setS(reset);
  return <div>{s}</div>;
}

export function App() {
  return <Child reset={() => 0} />;
}
