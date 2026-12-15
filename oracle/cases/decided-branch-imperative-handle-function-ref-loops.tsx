// oracle: react=loop
// oracle: default=tp
// #544: the twin: a function ref takes the first side, and this one calls the handle at once.
import { forwardRef, useImperativeHandle, useState } from "react";

const Kid = forwardRef<any, any>(function Kid(_props, ref) {
  const [n, setN] = useState(0);
  useImperativeHandle(ref, () => ({ go() { setN((x) => x + 1); } }), [n]);
  return <i>{n}</i>;
});

export function App() {
  return <Kid ref={(h: any) => { if (h) h.go(); }} />;
}
