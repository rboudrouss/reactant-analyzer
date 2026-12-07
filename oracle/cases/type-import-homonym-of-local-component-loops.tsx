// @file App.tsx
// oracle: react=loop
// oracle: default=disclosed
// oracle: warnUnfollowedHandOvers=tp
// #494's neighbour: `Item` is the file's own function, which calls the prop
// while it renders; a type-only import of the same name from `./list` binds
// no value. `./list` exports no `Item` value, only a type and a default: the
// element is never that default. The analysis reads the element as the
// import's, a child it does not resolve: a hand-over.
import { useState } from "react";
import type { Item } from "./list";
function Item(p: { onPick: (v: number) => void }) {
  p.onPick(Math.random());
  return null;
}
export function App() {
  const [s, setS] = useState(0);
  return (
    <div>
      {s}
      <Item onPick={setS} />
    </div>
  );
}
// @file list.tsx
export type Item = { title: string };
export default function List() {
  return <ul />;
}
