// oracle: react=loop
// oracle: default=disclosed
// oracle: warnUnfollowedHandOvers=tp
// #468: a memo with an empty deps array runs once, but what its body hands
// to code the analysis does not follow (`make` is a binding the program
// assigns) is kept there: the render calls what that code returned, which
// calls the setter.
import { useMemo, useState } from "react";

let make: any = (set: any) => ({ run: () => 1 });
make = (set: any) => ({
  run: () => {
    set((c: number) => c + 1);
    return 1;
  },
});

export function App() {
  const [n, setN] = useState(0);
  const k = useMemo(() => make(setN), []);
  const v = k.run();
  return <div>{n}{v}</div>;
}
