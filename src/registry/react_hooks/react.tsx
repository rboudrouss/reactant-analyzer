// The hooks of react 19.3.1 as react-dom runs them, written so that a call is
// inlined like a call of a program's own custom hook. Each states what React
// calls, when, and what it hands back; `__react_*` names are values the
// analysis does not know. Line numbers are those of
// react-dom/cjs/react-dom-client.development.js 19.3.1.
import { useState, useCallback, useEffect } from "react";

// mountTransition l.9396, startTransition l.9250: isPending goes true, the
// callback is called at once, isPending goes back false. One function for the
// life of the component.
export function useTransition() {
  const [isPending, setPending] = useState(false);
  const startTransition = useCallback((callback) => {
    setPending(true);
    callback();
    setPending(false);
  }, []);
  return [isPending, startTransition];
}

// mountDeferredValueImpl l.9215, updateDeferredValueImpl l.9228: a render hands
// back the value, or one an earlier render saw (the initial value first).
export function useDeferredValue(value) {
  return __react_unknown ? value : __react_earlier;
}

// mountSyncExternalStore l.8491, updateSyncExternalStore l.8544: every render
// calls getSnapshot (getServerSnapshot while hydrating). A passive effect calls
// subscribe, again when subscribe changes; a commit or a notification
// (updateStoreInstance l.8620, subscribeToStore l.8625) that finds another
// snapshot renders again, which is the effect on `next` below. The comparison
// is `Object.is`, so only a snapshot that is new every time is known never to
// settle: a cycle of these writes alone is claimed where the stored value
// surely changes, one a write of the program closes is claimed as any is.
export function useSyncExternalStore(subscribe, getSnapshot, getServerSnapshot) {
  const [snapshot, setSnapshot] = useState(() =>
    __react_unknown && getServerSnapshot ? getServerSnapshot() : getSnapshot(),
  );
  const next = getSnapshot();
  useEffect(
    () =>
      subscribe(() => {
        const latest = getSnapshot();
        setSnapshot(latest);
      }),
    [subscribe],
  );
  useEffect(() => {
    setSnapshot(next);
  }, [next]);
  return snapshot;
}

// mountActionState l.8853 keeps initialState as it is. dispatchActionState
// l.8716 calls action(previousState, payload) in a transition (l.8752) and
// stores what it returns, awaited (l.8850). One function for the life of the
// component.
export function useActionState(action, initialState) {
  const [state, setState] = useState(() => initialState);
  const [isPending, setPending] = useState(false);
  const dispatch = useCallback(async (payload) => {
    setPending(__react_unknown);
    setState(await action(state, payload));
  }, []);
  return [state, dispatch, isPending];
}

// mountOptimistic l.8677, updateOptimisticImpl l.8701: a render hands back the
// passthrough value, or what the pending actions make of it, the reducer
// running during that render. The function stores an optimistic value, and the
// end of the transition, a later turn, brings the passthrough back. One
// function for the life of the component.
export function useOptimistic(passthrough, reducer) {
  const [optimistic, setOptimistic] = useState(() => passthrough);
  const addOptimistic = useCallback(async (action) => {
    setOptimistic(reducer ? reducer(passthrough, action) : action);
    await __react_transition;
    setOptimistic(passthrough);
  }, []);
  if (reducer && __react_unknown) reducer(passthrough, __react_unknown);
  return [__react_unknown ? passthrough : optimistic, addOptimistic];
}

// Calls nothing and hands nothing back; only DevTools calls `format`.
export function useDebugValue() {}
