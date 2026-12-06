// oracle: react=loop
// oracle: assume=packagePropsRunOnEvents fn
// oracle: assume=packagePropsRunOnEvents,programEventsMissPackageHandlers fn
// #472's neighbour: the component the inline object is handed to passes its
// closure on to a package's component, which calls it after every commit:
// the Info hand-over row at that component's own element discloses it, as
// for the same object bound to a name. Under the assumption that a package
// calls its function props from events only, that row is gone: the
// assumption's price, as for the named form.
import { useState } from "react";
import { EffectCalls } from "ext";

function Mid({ api }: { api: { tick: () => void } }) {
  return <EffectCalls fn={api.tick} />;
}

export function App() {
  const [n, setN] = useState(0);
  return (
    <>
      <Mid api={{ tick: () => setN(n + 1) }} />
      {n}
    </>
  );
}
