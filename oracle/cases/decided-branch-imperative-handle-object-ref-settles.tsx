// oracle: react=converges
// oracle: default=tn
// #544: React's `useImperativeHandle` calls a function ref, else writes `current`: a `useRef` object takes the second side, so the handle reaches no code the analysis does not see.
import { forwardRef, useImperativeHandle, useRef, useState } from "react";

const Kid = forwardRef<any, any>(function Kid(_props, ref) {
  const [n, setN] = useState(0);
  useImperativeHandle(ref, () => ({ go() { setN((x) => x + 1); } }), [n]);
  return <i>{n}</i>;
});

export function App() {
  const r = useRef<any>(null);
  return (
    <div onClick={() => r.current?.go()}>
      <Kid ref={r} />
    </div>
  );
}
