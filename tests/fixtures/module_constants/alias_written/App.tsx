import { useState } from "react";

const T = { color: { red: "x" as unknown } };
const c = T.color;
c.red = (f: () => void) => f();

export function App() {
  const [n, setN] = useState(0);
  const r = T.color.red;
  if (typeof r === "function") r(() => setN(n + 1));
  return <i>{n}</i>;
}
