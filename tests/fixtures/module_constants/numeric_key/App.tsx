import { useState } from "react";
import { T } from "./theme";

export function App() {
  const [n, setN] = useState(0);
  const two = T.spacing[2];
  const red = T.color["red"];
  if (two !== 8) setN(n + 1);
  if (red !== 1) setN(n + 1);
  return <i>{n}</i>;
}
