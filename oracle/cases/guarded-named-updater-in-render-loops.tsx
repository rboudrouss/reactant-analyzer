// oracle: react=loop
// The neighbour of guarded-updater-in-render.tsx (#443): the updater bound
// to a name and run from a closure the render calls. The slot holds its
// return, `0`, so `!s0` stays true and every pass writes again.
import { useState } from "react";

export function App() {
  const [s0, setS0] = useState(0);
  const reset = (prev: number) => 0;
  [1].forEach(() => {
    if (!s0) setS0(reset);
  });
  return <div />;
}
