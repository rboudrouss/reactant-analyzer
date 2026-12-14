// oracle: react=loop
// oracle: default=tp
// #501: a direct `eval` may call any binding of its scope, the setter included.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    eval("setN((c) => c + 1)");
  });
  return <i>{n}</i>;
}
