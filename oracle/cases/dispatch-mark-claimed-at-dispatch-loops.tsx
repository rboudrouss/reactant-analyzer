// oracle: react=loop
// #439's neighbour where a dispatch row does hold the write: `Btn`'s effect
// clicks its button after every commit, whose `onClick` is the parent's
// closure counting the state up. The write is claimed once, at the
// dispatching call; the prop's own row is a listener's, which that row holds.
import { useEffect, useRef, useState } from "react";

function Btn({ onPress }: { onPress: () => void }) {
  const r = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    r.current?.click();
  });
  return <button ref={r} onClick={onPress} />;
}
export function App() {
  const [c, setC] = useState(0);
  return (
    <>
      <Btn onPress={() => setC(c + 1)} />
      {c}
    </>
  );
}
