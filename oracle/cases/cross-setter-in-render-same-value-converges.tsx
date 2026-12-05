// oracle: react=converges
// #447: the child calls its parent's setter on every render with the value
// the parent's slot holds. A parent's slot takes a normal update, which React
// drops when it stores what the slot holds (the eager bailout): no re-render.
// The analysis does not know the slot's value at that call: a Warning (a
// tolerated fp), never the Error it was.
import { useState } from "react";

const Child = ({ reset }: { reset: (v: number) => void }) => {
  reset(0);
  return <span />;
};
export function App() {
  const [count, setCount] = useState(0);
  return (
    <>
      <Child reset={() => setCount(0)} />
      {count}
    </>
  );
}
