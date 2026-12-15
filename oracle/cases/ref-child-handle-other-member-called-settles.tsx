// oracle: react=converges
// #551: as a handle `useImperativeHandle` gives a parent's ref.
import { forwardRef, useEffect, useImperativeHandle, useRef, useState } from "react";
const Kid = forwardRef<any, any>(function Kid(_p, ref) {
  const [n, setN] = useState(0);
  useImperativeHandle(ref, () => ({ go() { setN((c) => c + 1); }, look() {} }), []);
  return <i>{n}</i>;
});
export function App() {
  const r = useRef<any>(null);
  const [m, setM] = useState(0);
  useEffect(() => { r.current?.look(); }, [m]);
  return <><Kid ref={r} /><b onClick={() => { r.current?.go(); setM(m + 1); }}>{m}</b></>;
}
