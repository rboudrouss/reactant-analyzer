// oracle: react=loop
// found by: oracle fuzz --seed 987054698, program 366 (fn); also seeds 161740063 (445, through an alias) and 495376428 (751, in a child); on 872b016, seeds 456746795 (799), 133894101 (476), 281444109 (561), 529335444 (461), 636211511 (564), 229231635 (633, in a child) and 987904086 (156, `s0 ? 0 : true && setS0((prev) => 0)`)
// React loops (render-phase) through App; a setter-in-render Warning since #443 (silent before: fn)
// A render-phase update always re-renders, whatever the value: the guard
// stays true and React gives up after its re-render limit. The settling
// proof read the updater `(prev) => 0` as the value stored, a function, so
// `!s0` died under it; the slot holds its return, `0`.
import { useState } from "react";

export function App() {
  const [s0, setS0] = useState(0);
  if (!s0) {
    setS0((prev) => 0);
  }
  return <div />;
}
