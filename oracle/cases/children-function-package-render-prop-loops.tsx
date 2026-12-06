// oracle: react=loop
// oracle: default=disclosed
// oracle: warnUnfollowedHandOvers=tp
// #440: a package component calls its `children` while it renders (a
// render prop), whose element calls the owner's setter while it renders.
// The setter, held by a closure handed to package code, is claimed where
// the closure is written (the same row as on main, which read the child as
// an array).
import { useState } from "react";
import { RenderProp } from "ext";

function Loud(p: { onCheckedChange: (v: number) => void }) {
  p.onCheckedChange(Math.random());
  return null;
}
export function App() {
  const [c, setC] = useState(0);
  return (
    <>
      <RenderProp>{() => <Loud onCheckedChange={setC} />}</RenderProp>
      {c}
    </>
  );
}
