// oracle: react=loop
// The child's handle is what the parent's ref object holds from then on (#496).
import { forwardRef, useEffect, useImperativeHandle, useRef, useState } from "react";
type Handle = { go(): void };
const Child = forwardRef<Handle, { set: (f: (c: number) => number) => void }>(function Child({ set }, ref) {
  useImperativeHandle(ref, () => ({ go() { set((c) => c + 1); } }), [set]);
  return null;
});
export function App() {
  const [n, setN] = useState(0);
  const child = useRef<Handle>(null);
  useEffect(() => { child.current?.go(); });
  return <><Child ref={child} set={setN} />{n}</>;
}
