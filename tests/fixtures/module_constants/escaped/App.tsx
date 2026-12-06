import { useState } from "react";
import { mutate } from "ext";

const T = { run: "no" as unknown };
mutate(T);

export function App() {
  const [n, setN] = useState(0);
  const r = T.run;
  if (typeof r === "function") r(() => setN(n + 1));
  return <i>{n}</i>;
}
