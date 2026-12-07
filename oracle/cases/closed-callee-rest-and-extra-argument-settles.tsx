// oracle: react=converges
// oracle: default=tn
// oracle: warnUnfollowedHandOvers=tn
// #435: an argument a function of the program takes through a rest
// parameter, or has no parameter for, is that body's: neither body calls it.
import { useState } from "react";

function count(...xs: unknown[]) {
  return xs.length;
}

function first(a: unknown, b?: unknown) {
  return a === undefined || b === undefined;
}

export function App() {
  const [n, setN] = useState(0);
  const l = count(setN, 1);
  const m = 1 + count(1, setN);
  // @ts-expect-error an argument past the parameters
  const e = first(1, 2, setN);
  return <p>{l}{m}{String(e)}{n}</p>;
}
