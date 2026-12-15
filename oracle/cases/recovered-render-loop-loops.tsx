// oracle: react=loop
// React aborts the child's render ("Too many re-renders"), then recovers by a render without it.
import { useEffect, useState, useTransition } from "react";
function Child() {
  const [s, setS] = useState(2);
  setS(1);
  return <i>{s}</i>;
}
export function App() {
  const [pending, start] = useTransition();
  useEffect(() => { start(() => {}); }, []);
  return <div>{pending && <Child />}</div>;
}
