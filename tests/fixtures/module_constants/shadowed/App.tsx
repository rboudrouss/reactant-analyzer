import { useState } from "react";

const T = { size: 4 };

function grow(T: { size: number }) {
  T.size = 5;
  return T;
}

export function App() {
  const [n, setN] = useState(0);
  const size = T.size;
  if (size !== 4) setN(n + 1);
  grow({ size: n });
  return <i>{n}</i>;
}
