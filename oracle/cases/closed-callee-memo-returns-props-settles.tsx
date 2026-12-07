// oracle: react=converges
// oracle: default=tn
// oracle: warnUnfollowedHandOvers=tn
// #485: the memo's body hands the props to a function of the program the
// analysis runs, which returns them and calls nothing: the parent's setter in
// `onClick` runs on a click only. Was a Warning, "called in a useMemo body".
import { useMemo, useState } from "react";

function merge(p: any): any {
  return p;
}

function Button(inProps: any) {
  const props = useMemo(() => merge(inProps), [inProps]);
  return <button {...props} />;
}

export function App() {
  const [n, setN] = useState(0);
  return <Button onClick={() => setN(n + 1)}>{n}</Button>;
}
