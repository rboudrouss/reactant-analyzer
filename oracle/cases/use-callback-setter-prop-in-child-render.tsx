// oracle: react=loop
// oracle: known=fn #320
// found by: oracle fuzz --seed 246579621, program 990 (fn), shrunk then reduced by hand
// React loops (render-budget) through App, Child; no loop claim on them
// The parent's `useCallback` writes its state; the child calls it during
// render. A plain arrow (Error) or a `useMemo`-returned closure (Warning) is
// reported: the value a `useCallback` hands back is not a closure once it
// leaves the component. Fixed by c75d217 on the unmerged stack (#332).
import { useState, useCallback } from "react";

function Child({ onRender }) {
  onRender();
  return <div />;
}

export function App() {
  const [items, setItems] = useState(0);
  const reset = useCallback(() => setItems([]), []);
  return <Child onRender={reset} />;
}
