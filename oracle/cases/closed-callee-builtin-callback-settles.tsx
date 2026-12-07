// oracle: react=converges
// oracle: default=tn
// oracle: warnUnfollowedHandOvers=tn
// #485: a function of the program handed to an array method by name is a
// body the analysis runs on the entries: it calls none of them.
import { useState } from "react";

function size(s: unknown) {
  return typeof s === "function" ? 1 : 0;
}

export function App() {
  const [n, setN] = useState(0);
  const sizes = [setN].map(size);
  return <div>{n}{sizes[0]}</div>;
}
