// oracle: react=loop
// #447's neighbour: the child stores a new object into its parent's slot on
// every render, which no bailout drops: the parent re-renders at every
// render, the certified Error.
import { useState } from "react";

const Child = ({ reset }: { reset: (v: object) => void }) => {
  reset({});
  return <span />;
};
export function App() {
  const [o, setO] = useState<object>({});
  return (
    <>
      <Child reset={setO} />
      {String(!!o)}
    </>
  );
}
