// @file App.tsx
// oracle: react=loop
// oracle: default=disclosed
// oracle: warnUnfollowedHandOvers=tp
// #419. A write rooted at an import of the constant, in another file, makes
// its members no longer the literal's: the member read here is the function
// written there, which calls the callback in the render.
import { useState } from "react";
import { T } from "./consts";
import "./install";

export function App() {
  const [n, setN] = useState(0);
  const run = T.run;
  if (typeof run === "function") run(() => setN(n + 1));
  return <i>{n}</i>;
}

// @file consts.ts
export const T: { run: unknown } = { run: "none" };

// @file install.ts
import { T } from "./consts";
T.run = (f: () => void) => f();
