// oracle: react=loop
// oracle: known=fn
// found by: oracle fuzz --seed 744441413, program 968 (fn)
// React loops (render-budget) through App; no loop claim on them
// The effect has no deps: it runs after every render and its last write is
// `s0 + 1`, so the state never stops moving. One module helper takes the
// setter as a parameter and is called twice, a constant first. The second call
// alone, two distinct helpers, the two writes inline or a closure over the
// setter keep the Warning; calling the helper with `s0` first (the last write
// is then the constant 2, and React settles) is a Warning too.
// A Warning on 1bb4def, silent since 6b31301 (#332, the writer walk reads the
// call relation and binds nothing): a regression.
import { useState, useEffect } from "react";

function bump0(set, n) {
  set(n + 1);
}

export function App() {
  const [s0, setS0] = useState(1);
  useEffect(() => {
    bump0(setS0, 1);
    bump0(setS0, s0);
  });
  return <div />;
}
