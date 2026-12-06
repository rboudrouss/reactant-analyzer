import { useState } from "react";
import * as Th from "./consts";

export function App() {
  const [n, setN] = useState(0);
  (Th.T.color as any).red = 1;
  const r = Th.T.color.red;
  if (r === 1) setN(n + 1);
  return <i>{n}</i>;
}
