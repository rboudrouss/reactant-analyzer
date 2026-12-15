// oracle: react=loop
// `useActionState`'s function called in an effect with no deps (#496).
import { useActionState, useEffect } from "react";
export function App() {
  const [s, act] = useActionState((p: number) => p, 0);
  useEffect(() => { act(); });
  return <i>{s}</i>;
}
