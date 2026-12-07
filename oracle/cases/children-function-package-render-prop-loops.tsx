// oracle: react=loop
// #440: a package component calls its `children` while it renders (a
// render prop), whose element calls the owner's setter while it renders.
// `Loud`, which the analysis follows wherever an element names it (#492),
// claims the call in its own render.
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
