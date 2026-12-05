import { useState } from "react";

function Grid(p: any) {
  return <div>{p.n}</div>;
}
function pick(): any {
  return Grid;
}

export function ReturnsHandler() {
  const [n, setN] = useState(0);
  const handleEdit = (u: number) => {
    setN(u);
  };
  const T = pick();
  return <T n={n} columns={[{ key: "a", make: () => handleEdit }]} />;
}

export function ReturnsSetter() {
  const [n, setN] = useState(0);
  const T = pick();
  return <T n={n} make={() => setN} />;
}

export function ReturnsNewClosure() {
  const [n, setN] = useState(0);
  const T = pick();
  return <T n={n} make={() => () => setN(n + 1)} />;
}

export function ReturnsObject() {
  const [n, setN] = useState(0);
  const T = pick();
  return <T n={n} columns={[{ key: "a", make: () => ({ go: setN }) }]} />;
}
