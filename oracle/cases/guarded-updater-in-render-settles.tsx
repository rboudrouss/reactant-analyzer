// oracle: react=converges
// The twin of guarded-updater-in-render-expression.tsx (#443): the updater
// returns `1`, so `!s0` is false on the next pass and the write stops.
import { useState } from "react";

export function App() {
  const [s0, setS0] = useState(0);
  !s0 && setS0((prev) => 1);
  return <div />;
}
