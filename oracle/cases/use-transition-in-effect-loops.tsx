// oracle: react=loop
// The `startTransition` of `useTransition` called in an effect with no deps: isPending goes true and back, so every commit schedules another (#496).
import { useEffect, useTransition } from "react";
export function App() {
  const [p, start] = useTransition();
  useEffect(() => { start(() => {}); });
  return <i>{String(p)}</i>;
}
