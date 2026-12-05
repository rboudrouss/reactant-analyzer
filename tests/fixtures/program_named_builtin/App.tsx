import { useState } from 'react';

type S = (f: (c: number) => number) => void;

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

export function OwnMapHandsCallback() {
  const [n, setN] = useState(0);
  const o = {
    map(cb: (s: S) => void) {
      cb(setN);
      return 0;
    },
  };
  o.map((s) => s((c) => c + 1));
  return <p>{n}</p>;
}

export function OwnForEachNeverCalls() {
  const [n, setN] = useState(0);
  const o = {
    forEach(_cb: () => void) {
      return 0;
    },
  };
  o.forEach(() => setN((c) => c + 1));
  return <p>{n}</p>;
}

export function ArrayForEach() {
  const [n, setN] = useState(0);
  [1].forEach(() => setN((c) => c + 1));
  return <p>{n}</p>;
}
