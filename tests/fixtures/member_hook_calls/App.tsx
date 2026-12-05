import * as R from 'react';
import { useEffect, useState } from 'react';
import { trpc } from 'some-pkg';
import * as lib from 'other-pkg';
import * as h from './hooks';

export function PackageBinding() {
  const [n, setN] = useState(0);
  const v = trpc.useThing();
  useEffect(() => {
    setN((x) => x + 1);
  }, [v]);
  return <p>{n}</p>;
}

export function PackageNamespace() {
  const [n, setN] = useState(0);
  const v = lib.useThing();
  useEffect(() => {
    setN((x) => x + 1);
  }, [v]);
  return <p>{n}</p>;
}

export function PackageChain() {
  const [n, setN] = useState(0);
  const v = trpc.thing.useThing();
  useEffect(() => {
    setN((x) => x + 1);
  }, [v]);
  return <p>{n}</p>;
}

export function ProgramNamespaceFresh() {
  const [n, setN] = useState(0);
  const v = h.useFresh();
  useEffect(() => {
    setN((x) => x + 1);
  }, [v]);
  return <p>{n}</p>;
}

export function ProgramNamespaceConst() {
  const [n, setN] = useState(0);
  const v = h.useConst();
  useEffect(() => {
    setN((x) => x + 1);
  }, [v]);
  return <p>{n}</p>;
}

export function ReactNamespace() {
  const [n, setN] = R.useState(0);
  R.useEffect(() => {
    setN(n + 1);
  }, [n]);
  return <p>{n}</p>;
}

function useLoop() {
  const [a, setA] = useState(0);
  useEffect(() => {
    setA(a + 1);
  }, [a]);
  return a;
}

const api = { useLoop };

export function ProgramObject() {
  const v = api.useLoop();
  return <p>{v}</p>;
}

const pkg = { useThing: trpc.useThing };

export function PackageInObject() {
  const [n, setN] = useState(0);
  const v = pkg.useThing();
  useEffect(() => {
    setN((x) => x + 1);
  }, [v]);
  return <p>{n}</p>;
}

export function PropReceiver({ hooks }: { hooks: { useThing: () => unknown } }) {
  const [n, setN] = useState(0);
  const v = hooks.useThing();
  useEffect(() => {
    setN((x) => x + 1);
  }, [v]);
  return <p>{n}</p>;
}

export function PropShadowsNamespace({ h }: { h: { useConst: () => unknown } }) {
  const [n, setN] = useState(0);
  const v = h.useConst();
  useEffect(() => {
    setN((x) => x + 1);
  }, [v]);
  return <p>{n}</p>;
}

export function LocalShadowsNamespace() {
  const [n, setN] = useState(0);
  const h = (globalThis as any).lib;
  const v = h.useConst();
  useEffect(() => {
    setN((x) => x + 1);
  }, [v]);
  return <p>{n}</p>;
}
