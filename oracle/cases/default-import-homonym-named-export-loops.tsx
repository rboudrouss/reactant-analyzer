// @file App.tsx
// oracle: react=loop
// #494. `Loud` is the default import of `./Quiet`, its `Loud2`, which calls
// the setter while it renders: React loops. The file also exports a `Loud`
// that calls nothing; a default import never renders it.
import { useState } from "react";
import Loud from "./Quiet";
export function App() {
  const [s, setS] = useState(0);
  return (
    <div>
      {s}
      <Loud onPick={setS} />
    </div>
  );
}
// @file Quiet.tsx
export function Loud() {
  return <i />;
}
export default function Loud2(p: { onPick: (v: number) => void }) {
  p.onPick(Math.random());
  return null;
}
