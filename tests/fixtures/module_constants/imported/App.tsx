import { useState } from "react";
import { T } from "./theme";

export function App() {
  const [n, setN] = useState(0);
  const size = T.size;
  if (size !== 4) setN(n + 1);
  return <i>{n}</i>;
}
