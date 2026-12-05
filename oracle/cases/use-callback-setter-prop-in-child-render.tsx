// oracle: react=loop
// found by: oracle fuzz --seed 246579621, program 990 (fn), shrunk then reduced by hand
// React loops (render-budget) through App, Child; a false negative on 1bb4def
// The parent's `useCallback` writes its state; the child calls it during
// render. A plain arrow (Error) or a `useMemo`-returned closure (Warning) is
// reported: the value a `useCallback` hands back is not a closure once it
// leaves the component. Fixed by c75d217 (#332): a Warning on main since 30c405b.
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
