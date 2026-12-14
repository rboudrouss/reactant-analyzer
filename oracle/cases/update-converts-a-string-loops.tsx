// oracle: react=loop
// oracle: default=tp
// #523: `++` converts a string first: `"5"++` leaves the number 6, `"a"++`
// leaves NaN, a number; neither is a concatenation.
import { useEffect, useState } from "react";

export function App() {
  const [n, setN] = useState(0);
  useEffect(() => {
    let y: any = "5";
    let w: any = "a";
    y++;
    w++;
    if (y === 6 && typeof w === "number") setN((c) => c + 1);
  });
  return <i>{n}</i>;
}
