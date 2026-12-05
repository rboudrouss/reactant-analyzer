type S = (f: (c: number) => number) => void;

export function bumpImported(set: S) {
  set((c) => c + 1);
}
