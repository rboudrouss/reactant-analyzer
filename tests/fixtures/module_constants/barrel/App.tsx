import { useState } from "react";
import { T } from "./theme";

export function App() {
  const [n, setN] = useState(0);
  const level = T.color.level;
  if (level !== 2) setN(n + 1);
  return <i>{n}</i>;
}
