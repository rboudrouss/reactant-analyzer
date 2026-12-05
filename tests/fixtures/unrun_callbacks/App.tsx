import { useState } from 'react';
import { bumpImported } from './bump';

type S = (f: (c: number) => number) => void;

function bump(set: S) {
  set((c) => c + 1);
  return 0;
}

const bumpArrow = (set: S) => {
  set((c) => c + 1);
};

export function MapModuleFunction() {
  const [n, setN] = useState(0);
  const r = [setN].map(bump);
  return <p>{n}{r.length}</p>;
}

export function ForEachModuleArrow() {
  const [n, setN] = useState(0);
  [setN].forEach(bumpArrow);
  return <p>{n}</p>;
}

export function SomeModuleFunction() {
  const [n, setN] = useState(0);
  [setN].some(bump);
  return <p>{n}</p>;
}

export function ForEachImported() {
  const [n, setN] = useState(0);
  [setN].forEach(bumpImported);
  return <p>{n}</p>;
}

function ForEachProp({ f }: { f: (s: S) => void }) {
  const [n, setN] = useState(0);
  [setN].forEach(f);
  return <p>{n}</p>;
}

export function Parent() {
  return <ForEachProp f={bump} />;
}

export function PastBudget() {
  const [n, setN] = useState(0);
  const local = (s: S) => {
    s((c) => c + 1);
  };
  [0].forEach(() => [0].forEach(() => [0].forEach(() => [setN].forEach(local))));
  return <p>{n}</p>;
}

export function OwnForEach() {
  const [n, setN] = useState(0);
  const o = {
    forEach(_cb: () => void) {
      setN((c) => c + 1);
    },
  };
  o.forEach(() => {});
  return <p>{n}</p>;
}

export function ForEachLocal() {
  const [n, setN] = useState(0);
  const local = (s: S) => {
    s((c) => c + 1);
  };
  [setN].forEach(local);
  return <p>{n}</p>;
}
