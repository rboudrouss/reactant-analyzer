// oracle: react=loop
// oracle: default=tp
// oracle: warnUnfollowedHandOvers=tp
// #485, the twin: the function the memo's body runs calls the member of the
// props it is handed, the parent's setter with a new value: React loops.
import { useMemo, useState } from "react";

function fire(p: any): any {
  p.onClick();
  return 1;
}

function Button(inProps: any) {
  const a = useMemo(() => fire(inProps), [inProps]);
  return <button {...inProps}>{a}</button>;
}

export function App() {
  const [n, setN] = useState(0);
  return <Button onClick={() => setN(n + 1)}>{n}</Button>;
}
