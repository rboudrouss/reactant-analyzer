// Random generator of small, well-typed React programs (docs/semantics.md §4).
//
// A program is a list of module helpers and a list of components; the last one
// is `App`, the root, rendered without props. A component may only render the
// components declared before it, so no program recurses. Every name a
// generated expression reads is in scope and of the right type, so a program
// that crashes in React is a generator bug or a shrinker step, never the norm.
//
// The vocabulary is chosen from the shapes the analyzer has been wrong on
// (issues #168-#181): functional updaters, setter calls in `&&` / ternary
// position, `useReducer`, cleanup writes, memo-carried loops, string growth,
// `return set(..)` through a helper, a child rendered twice, setter aliases.
// Constants stay below 4 so a guarded program settles in a handful of renders.
// The world is open on two sides: a program may span several files, and a
// write may go through `ext`, a package the analyzer has no source for.

export function rng(seed) {
  let a = seed >>> 0;
  const next = () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
  const r = {
    next,
    int: (lo, hi) => lo + Math.floor(next() * (hi - lo + 1)),
    chance: (p) => next() < p,
    pick: (xs) => xs[Math.floor(next() * xs.length)],
    weighted: (pairs) => {
      const total = pairs.reduce((s, [w]) => s + w, 0);
      if (total === 0) return null;
      let x = next() * total;
      for (const [w, v] of pairs) if ((x -= w) < 0) return v;
      return pairs[pairs.length - 1][1];
    },
  };
  return r;
}

/** The calls the language makes that a write may run in ([`implicitly`](./print.mjs)). */
export const IMPLICIT = ["forof", "next", "spread", "pattern", "instanceof", "new", "static", "getter", "extends", "using"];

/** The ways a closure created before a write runs after it ([`later`](./print.mjs)). */
export const LATER = ["then", "microtask", "await", "generator", "call", "throw", "raise"];

/** What a function called twice makes around its parameter ([`twice`](./print.mjs)). */
export const MADE = ["closure", "curried", "object", "array", "instance"];

/** The hooks whose argument is a call of a module function given a closure ([`held`](./print.mjs)). */
export const HELD = ["ref", "state", "reducer", "callback"];

const num = (v) => ({ kind: "num", v });
const v = (name) => ({ kind: "var", name });

/** Generates program number `index` of the stream `seed`. */
export function generate(seed, index) {
  const r = rng(seed * 1_000_003 + index);
  const p = { kind: "program", helpers: [], comps: [] };
  const nComps = r.weighted([[5, 1], [4, 2], [2, 3]]);
  for (let i = 0; i < nComps; i++) {
    const isApp = i === nComps - 1;
    p.comps.push(genComp(r, p, isApp ? "App" : `C${i}`, isApp));
  }
  // Some programs are split across files that import each other: the module
  // helpers in `lib.tsx`, the first components in a file each. A component
  // renders only earlier ones, so moving out a prefix never makes a file import
  // `App.tsx`. The shrinker can fold anything back into it.
  if (r.chance(0.3)) {
    for (const h of p.helpers) h.file = "lib.tsx";
    const cut = r.int(0, nComps - 1);
    for (const [i, c] of p.comps.entries()) c.file = i < cut ? `${c.name}.tsx` : "App.tsx";
  }
  return p;
}

function helperName(p, base) {
  return `${base}${p.helpers.filter((h) => h.name.startsWith(base)).length}`;
}

function genComp(r, p, name, isApp) {
  const comp = { kind: "comp", name, exported: isApp || r.chance(0.5), props: [], body: [], declarations: [], view: null };
  // env.reads: [{ e: Expr, type }]; env.writers: [{ name, type, kind }]
  const env = { reads: [], writers: [], refs: [], fns: [], counter: 0 };
  if (!isApp) {
    const n = r.int(0, 2);
    for (let i = 0; i < n; i++) {
      const type = r.weighted([[4, "num"], [2, "fn"], [2, "obj"], [1, "str"], [1, "arr"]]);
      // The last callback prop may be `children`, which the parent writes as
      // the element's JSX child (#440).
      const pname = type === "fn" ? (i === n - 1 && r.chance(0.5) ? "children" : `on${i}`) : `p${i}`;
      // An optional callback prop: the parent may leave it undefined, and
      // every call of it is `on0?.(…)` (#301).
      const optional = type === "fn" && r.chance(0.5);
      // A default that allocates (`{ p0 = [] }`): where the parent passes
      // `undefined` or leaves the prop out, it is a new object at every render.
      const dflt = (type === "obj" || type === "arr") && r.chance(0.7) ? literal(r, { reads: [] }, type, 0) : null;
      comp.props.push({ name: pname, type, optional, default: dflt });
      if (type === "fn") env.writers.push({ name: pname, type: "num", kind: "propfn", optional });
      else env.reads.push({ e: v(pname), type });
    }
  }

  const nStates = isApp ? r.int(1, 3) : r.int(0, 2);
  for (let i = 0; i < nStates; i++) addState(r, p, comp, env, i);
  if (r.chance(0.15)) addReducer(r, p, comp, env);
  if (r.chance(0.15)) {
    const name = `r${env.refs.length}`;
    comp.body.push({ kind: "ref", name, init: num(0) });
    env.refs.push(name);
    env.reads.push({ e: { kind: "member", obj: v(name), prop: "current" }, type: "num" });
  }
  if (r.chance(0.2)) {
    const type = r.pick(["num", "obj"]);
    const name = `m${comp.body.length}`;
    comp.body.push({ kind: "memo", name, body: genExpr(r, env, type, 2), deps: genDeps(r, env, false) });
    env.reads.push({ e: v(name), type });
  }
  if (r.chance(0.15)) {
    const name = `obj${comp.body.length}`;
    comp.body.push({ kind: "local", name, value: genExpr(r, env, "obj", 1, true) });
    env.reads.push({ e: v(name), type: "obj" });
  }
  // A local that is a value or a fresh default (#304): `x ?? {}`, `x || []`,
  // `c ? x : {}`, the shape of `const opts = config.opts ?? {}`.
  if (r.chance(0.15)) {
    const type = r.pick(["obj", "arr"]);
    const reads = env.reads.filter((x) => x.type === type);
    const base = reads.length && r.chance(0.8) ? r.pick(reads).e : literal(r, env, type, 0);
    const name = `or${comp.body.length}`;
    comp.body.push({ kind: "local", name, value: fallback(r, env, type, base, 1) });
    env.reads.push({ e: v(name), type });
  }
  // An element read through a name: the container is a local, the read
  // another (#307).
  if (r.chance(0.12)) {
    const type = r.pick(["obj", "arr"]);
    const reads = env.reads.filter((x) => x.type === type);
    const base = reads.length && r.chance(0.7) ? r.pick(reads).e : literal(r, env, type, 0);
    const { obj, idx } = container(r, env, type, base, 1);
    const holder = `xs${comp.body.length}`;
    comp.body.push({ kind: "local", name: holder, value: obj });
    const name = `el${comp.body.length}`;
    comp.body.push({ kind: "local", name, value: { kind: "index", obj: v(holder), idx } });
    env.reads.push({ e: v(name), type });
  }
  // A hook called here without its last argument, and with it through a
  // route the analysis does not inline: an alias, `call`, `apply`, `bind`, a
  // member of a table, a hook the component defines (#296).
  if (r.chance(0.1)) {
    let h = p.helpers.find((x) => x.kind === "kick");
    if (!h) p.helpers.push((h = { kind: "kick", name: helperName(p, "useKick"), capped: r.chance(0.5) }));
    comp.body.push({
      kind: "kick",
      hook: h.name,
      on: genExpr(r, env, "bool", 1),
      route: r.pick(["alias", "call", "apply", "bind", "table", "local"]),
    });
  }
  if (r.chance(0.15) && env.writers.some((w) => w.kind === "setter")) {
    const target = r.pick(env.writers.filter((w) => w.kind === "setter"));
    const name = `alias${comp.body.length}`;
    comp.body.push({ kind: "alias", name, of: target.name });
    env.writers.push({ ...target, name, kind: "setter" });
  }
  // A function declaration, used above where it is written, after the `return`
  // or at the end of the body (#529): by the callbacks, effects, deps and child
  // props below, and by the render itself.
  if (r.chance(0.15) && env.writers.length) {
    const name = `fd${comp.body.length}`;
    const inner = { ...env, reads: [...env.reads, { e: v("x"), type: "num" }] };
    const body = genStmts(r, p, inner, "callback", r.int(1, 2), 1);
    comp.declarations.push({ kind: "fndecl", name, param: "x", body, after: r.chance(0.7) });
    env.fns.push(name);
    if (r.chance(0.15)) comp.body.push({ kind: "call", target: name, arg: genExpr(r, env, "num", 1) });
  }
  if (r.chance(0.15) && env.writers.length) {
    const name = `cb${comp.body.length}`;
    const inner = { ...env, reads: [...env.reads, { e: v("x"), type: "num" }] };
    const body = genStmts(r, p, inner, "callback", r.int(1, 2), 1);
    comp.body.push({ kind: "callback", name, param: "x", body, deps: genDeps(r, env, false) });
    env.fns.push(name);
  }
  // A closure a hook keeps, made by a call written in the hook's argument (#561).
  if (r.chance(0.12) && env.writers.length) {
    let box = p.helpers.find((h) => h.kind === "box");
    if (!box) p.helpers.push((box = { kind: "box", name: "box" }));
    const name = `held${comp.body.length}`;
    const inner = { ...env, reads: [...env.reads, { e: v("x"), type: "num" }] };
    comp.body.push({ kind: "held", name, via: r.pick(HELD), box: box.name, param: "x", body: genStmts(r, p, inner, "callback", r.int(1, 2), 1) });
    env.fns.push(name);
  }
  // A render-phase write, guarded or not; rare, it is the loudest shape.
  if (r.chance(0.12) && env.writers.length) {
    const w = genWrite(r, p, env, "render");
    comp.body.push(r.chance(0.7) ? { kind: "if", cond: genExpr(r, env, "bool", 1), then: [w], else: [] } : w);
  }
  if (r.chance(0.2)) addReactHook(r, p, comp, env);
  const nEffects = r.weighted([[2, 0], [5, 1], [3, 2], [1, 3]]);
  for (let i = 0; i < nEffects; i++) {
    const body = genStmts(r, p, env, "effect", r.int(1, 2), 2);
    const cleanup = r.chance(0.15) ? genStmts(r, p, env, "cleanup", 1, 1) : null;
    comp.body.push({ kind: "effect", layout: r.chance(0.15), cast: r.chance(0.1), body, cleanup, deps: genDeps(r, env, true) });
  }
  comp.view = genView(r, p, comp, env);
  return comp;
}

function addState(r, p, comp, env, i) {
  const type = r.weighted([[6, "num"], [2, "obj"], [1, "str"], [1, "bool"], [1, "arr"]]);
  const name = `s${i}`;
  const setter = `setS${i}`;
  const init = initFor(r, type);
  if (type === "num" && r.chance(0.1)) {
    let hook = p.helpers.find((h) => h.kind === "hook");
    if (!hook) p.helpers.unshift((hook = { kind: "hook", name: "useSlot" }));
    comp.body.push({ kind: "custom", hook: hook.name, name, setter, init });
  } else {
    comp.body.push({ kind: "state", name, setter, init, lazy: r.chance(0.05) });
  }
  env.reads.push({ e: v(name), type });
  env.writers.push({ name: setter, type, kind: "setter", state: name });
}

// React's other hooks (#496), with the values and writers they hand back. Their
// dispatchers throw in a render, so they are added once the render writes are.
function addReactHook(r, p, comp, env) {
  const at = comp.body.length;
  const read = (name, type) => env.reads.push({ e: v(name), type });
  const dispatcher = (name) => env.writers.push({ name, type: "num", kind: "dispatch", noRender: true });
  const type = r.pick(["num", "obj"]);
  switch (r.weighted([[3, "transition"], [2, "deferred"], [2, "store"], [3, "action"], [2, "optimistic"], [3, "handle"]])) {
    case "transition": {
      const start = `start${at}`;
      comp.body.push({ kind: "usetransition", pending: `pend${at}`, start });
      read(`pend${at}`, "bool");
      env.starts = [start];
      break;
    }
    case "deferred":
      comp.body.push({ kind: "deferred", name: `df${at}`, value: genExpr(r, env, type, 1) });
      read(`df${at}`, type);
      break;
    case "store": {
      let subscribe = null;
      if (r.chance(0.7)) {
        let h = p.helpers.find((x) => x.kind === "subscribe");
        if (!h) p.helpers.push((h = { kind: "subscribe", name: "subscribe0" }));
        subscribe = h.name;
      }
      comp.body.push({ kind: "store", name: `snap${at}`, subscribe, snapshot: genExpr(r, env, type, 1) });
      read(`snap${at}`, type);
      break;
    }
    case "action":
      comp.body.push({ kind: "action", name: `act${at}`, dispatch: `send${at}`, pending: `busy${at}`, action: reducerHelper(r, p, type), init: initialOf(type) });
      read(`act${at}`, type);
      read(`busy${at}`, "bool");
      dispatcher(`send${at}`);
      break;
    case "optimistic": {
      const base = genExpr(r, env, type, 1);
      comp.body.push({ kind: "optimistic", name: `opt${at}`, add: `add${at}`, base, reducer: reducerHelper(r, p, type) });
      read(`opt${at}`, type);
      dispatcher(`add${at}`);
      break;
    }
    case "handle": {
      const ref = r.chance(0.85) ? `h${at}` : null;
      comp.body.push({ kind: "handle", ref, body: genStmts(r, p, env, "effect", r.int(1, 2), 1), deps: genDeps(r, env, true) });
      break;
    }
  }
}

const initialOf = (type) => (type === "num" ? num(0) : { kind: "obj", spread: null, fields: [["v", num(0)]] });

function reducerHelper(r, p, type) {
  const name = helperName(p, "reduce");
  const s = v("s");
  const a = v("a");
  let body;
  if (type === "num") {
    body = r.pick([
      { kind: "bin", op: "+", l: s, r: a },
      { kind: "cond", c: { kind: "bin", op: "===", l: a, r: num(0) }, t: s, f: { kind: "bin", op: "+", l: s, r: a } },
      { kind: "fcall", fn: "Math.min", args: [{ kind: "bin", op: "+", l: s, r: a }, num(3)] },
    ]);
  } else {
    const bumped = { kind: "obj", spread: s, fields: [["v", { kind: "bin", op: "+", l: { kind: "member", obj: s, prop: "v" }, r: a }]] };
    body = r.pick([bumped, { kind: "cond", c: { kind: "bin", op: "===", l: a, r: num(0) }, t: s, f: bumped }, s]);
  }
  p.helpers.push({ kind: "reducer", name, body });
  return name;
}

function addReducer(r, p, comp, env) {
  const type = r.pick(["num", "obj"]);
  const name = reducerHelper(r, p, type);
  const sname = `rs${comp.body.length}`;
  const dispatch = `dispatch${comp.body.length}`;
  comp.body.push({ kind: "reducer", name: sname, dispatch, reducer: name, init: initialOf(type) });
  env.reads.push({ e: v(sname), type });
  env.writers.push({ name: dispatch, type: "num", kind: "dispatch" });
}

function initFor(r, type) {
  switch (type) {
    case "num":
      return num(r.int(0, 2));
    case "str":
      return { kind: "str", v: r.pick(["", "a"]) };
    case "bool":
      return { kind: "bool", v: r.chance(0.5) };
    case "obj":
      return { kind: "obj", spread: null, fields: [["v", num(0)]] };
    case "arr":
      return { kind: "arr", spread: null, items: [] };
  }
}

function genDeps(r, env, allowNone) {
  const shape = r.weighted([[allowNone ? 3 : 0, "none"], [2, "empty"], [5, "some"]]);
  if (shape === "none") return null;
  if (shape === "empty" || !env.reads.length) return [];
  const n = r.int(1, Math.min(2, env.reads.length));
  const picked = new Set();
  for (let i = 0; i < n; i++) picked.add(r.pick([...env.reads.map((x) => x.e), ...env.fns.map(v)]));
  return [...picked].filter((e) => e.kind === "var" || e.kind === "member");
}

function genStmts(r, p, env, where, n, depth) {
  const out = [];
  for (let i = 0; i < n; i++) {
    const s = genStmt(r, p, env, where, depth);
    if (s) out.push(s);
  }
  return out;
}

function genStmt(r, p, env, where, depth) {
  const shadowable = env.reads.filter((x) => x.e.kind === "var");
  const choice = r.weighted([
    [env.writers.length ? 8 : 0, "write"],
    [depth > 0 ? 2 : 0, "if"],
    [env.refs.length ? 1 : 0, "refset"],
    [env.fns.length ? 1 : 0, "call"],
    // A block constant under the name of an outer value, read in the block and
    // not after it (#521).
    [depth > 0 && shadowable.length ? 1 : 0, "shadow"],
    // A local written in a `try` before a throw, read by the handler (#522),
    // or written by a direct `eval` (#501).
    [depth > 0 ? 1 : 0, "trylet"],
    [depth > 0 ? 1 : 0, "evallet"],
    // `++` / `--` on a string, a boolean or null, its value read (#523).
    [depth > 0 ? 1 : 0, "incr"],
    // A block that calls a function it declares below the call (#529).
    [depth > 0 && env.writers.length ? 1 : 0, "fnblock"],
    [depth > 0 && env.starts ? 3 : 0, "transition"],
    // A local written by a call the language makes, read after it (#530).
    [depth > 0 ? 1 : 0, "implicitlet"],
    // A local a closure reads, written after the closure is created and
    // before it runs (#531).
    [depth > 0 ? 1 : 0, "laterlet"],
    // A value one call of a function closes over, after another call made
    // the same literal around another value (#553).
    [depth > 0 ? 1 : 0, "twicelet"],
  ]);
  switch (choice) {
    case "write":
      return genWrite(r, p, env, where);
    case "transition":
      return { kind: "transition", start: r.pick(env.starts), body: genStmts(r, p, env, where, r.int(1, 2), depth - 1) };
    case "if":
      return {
        kind: "if",
        cond: genExpr(r, env, "bool", 1),
        then: genStmts(r, p, env, where, 1, depth - 1),
        else: r.chance(0.3) ? genStmts(r, p, env, where, 1, depth - 1) : [],
      };
    case "shadow": {
      const { e, type } = r.pick(shadowable);
      const outside = binding(env, [[e.name, type]], false);
      return { kind: "shadow", name: e.name, value: genExpr(r, outside, type, 1), body: genStmts(r, p, env, where, r.int(1, 2), depth - 1) };
    }
    case "trylet":
    case "evallet":
    case "implicitlet":
    case "laterlet":
    case "twicelet": {
      const type = r.pick(["num", "bool"]);
      const inner = binding(env, [["t", type]]);
      return {
        kind: choice,
        ...(choice === "implicitlet" && { via: r.pick(IMPLICIT) }),
        ...(choice === "laterlet" && { via: r.pick(LATER) }),
        ...(choice === "twicelet" && { via: r.pick(MADE) }),
        init: genExpr(r, binding(env, [["t", type]], false), type, 1),
        value: genExpr(r, choice === "twicelet" ? binding(env, [["t", type]], false) : { ...inner, evaluated: choice === "evallet" }, type, 1),
        // The closure of a `laterlet` or a `twicelet` decides on `t`.
        cond:
          choice === "laterlet" || choice === "twicelet"
            ? genExpr(r, { ...inner, reads: [{ e: v("t"), type }] }, "bool", 1)
            : r.chance(0.3)
              ? genExpr(r, inner, "bool", 1)
              : null,
        body: genStmts(r, p, inner, where, r.int(1, 2), depth - 1),
      };
    }
    case "incr": {
      const inner = binding(env, [["u", "num"], ["w", "num"]]);
      return {
        kind: "incr",
        init: r.pick([{ kind: "str", v: "" }, { kind: "str", v: "a" }, { kind: "str", v: "1" }, { kind: "str", v: "2" }, { kind: "null" }, { kind: "bool", v: true }, num(1)]),
        op: r.pick(["u++", "++u", "u--", "--u"]),
        body: genStmts(r, p, inner, where, r.int(1, 2), depth - 1),
      };
    }
    case "fnblock": {
      const inner = binding(env, [["x", "num"]]);
      return { kind: "fnblock", name: `fb${depth}`, arg: genExpr(r, env, "num", 1), body: genStmts(r, p, inner, where, r.int(1, 2), depth - 1) };
    }
    case "refset": {
      const ref = r.pick(env.refs);
      return { kind: "refset", ref, value: genExpr(r, env, "num", 1) };
    }
    case "call":
      return { kind: "call", target: r.pick(env.fns), arg: genExpr(r, env, "num", 1), optional: r.chance(0.2) };
    default:
      return null;
  }
}

/**
 * `env` in a block that declares `names` (each `[name, type]`): an outer read
 * of one of them is no longer in scope; with `bound`, each is read as declared,
 * without, the declaration is still in its dead zone.
 */
function binding(env, names, bound = true) {
  const declared = new Set(names.map(([n]) => n));
  const root = (e) => (e.kind === "var" ? e.name : e.obj?.kind === "var" ? e.obj.name : null);
  const reads = env.reads.filter((x) => !declared.has(root(x.e)));
  return { ...env, reads: bound ? [...reads, ...names.map(([n, type]) => ({ e: v(n), type }))] : reads };
}

function genWrite(r, p, env, where) {
  const w = r.pick(env.writers);
  let arg;
  if (w.kind === "setter" && r.chance(0.3)) {
    const inner = { ...env, reads: [...env.reads, { e: v("prev"), type: w.type }] };
    arg = { kind: "updater", param: "prev", body: genExpr(r, inner, w.type, 2, false, "prev") };
  } else {
    arg = genExpr(r, env, w.type, 2);
  }
  const async = where === "effect" || where === "callback";
  // An optional call whose callee may be nullish skips its arguments, so
  // `f?.(setS0(…))` runs the write only when `f` is there (#301). The callee is
  // `ext`'s `absent` (undefined at run time, in any component), `ext`'s `format`
  // (a function: the write runs), or a callback prop the parent may leave
  // undefined (only in a child).
  const maybeAbsent = env.writers.filter((x) => x.kind === "propfn" && x.optional && x !== w);
  const wrap = r.weighted([
    [10, "plain"],
    [2, "and"],
    [2, "ternary"],
    [async ? 2 : 0, "timeout"],
    // In the render too: a promise reaction it schedules runs before the
    // render can be the last one (#506).
    [async ? 2 : 1, "then"],
    [1, "iife"],
    // Through a package the analyzer cannot see into (ADR-009's `Unknown`).
    [1, "runNow"],
    [async ? 1 : 0, "defer"],
    [w.type === "num" && w.kind === "setter" && arg.kind !== "updater" ? 2 : 0, "helper"],
    [5, "optarg"],
    // Yielded by a generator and called by the loop that drives it (#317).
    [1, "yield"],
    // Run by a direct `eval`, which may call any name of its scope (#501);
    // not an argument reading an import, which the compiler renames.
    [/"(name|fn)":"(absent|runNow|format)"/.test(JSON.stringify(arg)) ? 0 : 1, "eval"],
    // Run by a call the language makes: an iteration, a `new`, a getter
    // a spread reads... (#530).
    [1, "implicit"],
  ]);
  if (wrap === "helper") {
    let h = p.helpers.find((x) => x.kind === "bump" && r.chance(0.5));
    if (!h) {
      const form = r.pick(["call", "return", "arrow"]);
      h = { kind: "bump", name: helperName(p, "bump"), form, arg: genExpr(r, { reads: [{ e: v("n"), type: "num" }] }, "num", 1, false, "n") };
      p.helpers.push(h);
    }
    return { kind: "helpercall", helper: h.name, target: w.name, arg: genExpr(r, env, "num", 1), operand: h.form === "return" };
  }
  const s = { kind: "write", target: w.name, arg, wrap };
  if (wrap === "yield") {
    let h = p.helpers.find((x) => x.kind === "yielder");
    if (!h) p.helpers.push((h = { kind: "yielder", name: helperName(p, "yieldIt") }));
    s.via = h.name;
  }
  if (wrap === "and" || wrap === "ternary") s.cond = genExpr(r, env, "bool", 1);
  if (wrap === "implicit") s.via = r.pick(IMPLICIT);
  if (wrap === "optarg") s.via =r.weighted([[4, "absent"], [2, "format"], ...maybeAbsent.map((x) => [2, x.name])]);
  // `on0?.(…)`, `runNow?.(() => …)`: an optional call whose callee is never
  // nullish here, or a callback prop the parent may leave undefined.
  if (w.kind === "propfn") s.optional = w.optional || r.chance(0.15);
  if (wrap === "runNow" || wrap === "defer") s.wrapOptional = r.chance(0.2);
  // A TypeScript wrapper on the callee or the argument (#520); none in the
  // string `eval` runs, which is JavaScript.
  if (wrap !== "eval") s.cast = r.weighted([[8, false], [1, "callee"], [1, "arg"]]);
  return s;
}

/** A typed expression over `env.reads`; `prefer` biases toward one variable. */
function genExpr(r, env, type, depth, fresh = false, prefer = null) {
  const reads = env.reads.filter((x) => x.type === type);
  const preferred = prefer ? reads.filter((x) => x.e.kind === "var" && x.e.name === prefer) : [];
  if (preferred.length && r.chance(0.6) && depth > 0) {
    // Build on the preferred variable: `prev + 1`, `{ ...prev, v: .. }`.
    return grow(r, env, type, preferred[0].e, depth);
  }
  const leaf = () => (reads.length && r.chance(0.6) && !fresh ? r.pick(reads).e : literal(r, env, type, depth));
  if (depth <= 0) return leaf();
  const kind = r.weighted([[4, "leaf"], [4, "grow"], [type === "num" || type === "bool" ? 1 : 0, "cond"]]);
  if (kind === "leaf") return leaf();
  if (kind === "cond") return { kind: "cond", c: genExpr(r, env, "bool", depth - 1), t: genExpr(r, env, type, depth - 1), f: genExpr(r, env, type, depth - 1) };
  return grow(r, env, type, reads.length && !fresh ? r.pick(reads).e : literal(r, env, type, 0), depth);
}

function grow(r, env, type, base, depth) {
  if (type !== "bool" && r.chance(0.1)) return fallback(r, env, type, base, depth);
  if ((type === "obj" || type === "arr") && r.chance(0.08)) {
    const { obj, idx } = container(r, env, type, base, depth);
    return { kind: "index", obj, idx };
  }
  switch (type) {
    case "num":
      return r.weighted([
        [5, { kind: "bin", op: "+", l: base, r: num(r.int(1, 2)) }],
        [1, { kind: "bin", op: "*", l: base, r: num(2) }],
        [1, { kind: "bin", op: "%", l: base, r: num(3) }],
        [2, { kind: "fcall", fn: "Math.min", args: [{ kind: "bin", op: "+", l: base, r: num(1) }, num(3)] }],
        [1, { kind: "bin", op: "-", l: base, r: genExpr(r, env, "num", depth - 1) }],
      ]);
    case "str":
      return { kind: "bin", op: "+", l: base, r: { kind: "str", v: "x" } };
    case "bool":
      return r.weighted([
        [3, { kind: "bin", op: r.pick(["<", ">", "==="]), l: genExpr(r, env, "num", depth - 1), r: num(r.int(0, 3)) }],
        [1, { kind: "not", e: base }],
        [1, { kind: "bin", op: r.pick(["===", "!=="]), l: base, r: genExpr(r, env, "bool", 0) }],
      ]);
    case "obj":
      return r.weighted([
        [3, { kind: "obj", spread: base, fields: [["v", genExpr(r, env, "num", depth - 1)]] }],
        [2, { kind: "obj", spread: null, fields: [["v", genExpr(r, env, "num", depth - 1)]] }],
        [1, base],
      ]);
    case "arr":
      return r.weighted([
        [3, { kind: "arr", spread: base, items: [genExpr(r, env, "num", depth - 1)] }],
        [1, { kind: "arr", spread: null, items: [] }],
        [1, base],
      ]);
  }
}

// A value or a default that may be a new allocation (#303, #304): `l ?? d`,
// `l || d`, `c ? base : d`. The default `d` is generated fresh. A ternary's
// test is a generated boolean, `absent` or `runNow`. For `??` and
// `||`, the left side is a value that is never nullish (`base`), `ext`'s
// `absent` (always undefined), an optional call of `absent` (skipped:
// undefined) or of `format` (a string), or a ternary that may be `undefined`
// or `null`; `||` also falls back on `0`, `""` and `false`. A ternary's other
// arm is `base`, so the value is never nullish where it is read. Code an
// `eval` runs (`env.evaluated`) reads no import: the compiler renames them.
function fallback(r, env, type, base, depth) {
  const ext = env.evaluated ? 0 : 1;
  const d = genExpr(r, env, type, depth - 1, true);
  const form = r.pick(["coalesce", "or", "cond"]);
  if (form === "cond") {
    // The test may be a value the analysis cannot see: `absent` (undefined)
    // or `runNow` (a function).
    const c = r.weighted([[2, () => genExpr(r, env, "bool", 0)], [ext, () => v("absent")], [ext, () => v("runNow")]])();
    return r.chance(0.5) ? { kind: "cond", c, t: base, f: d } : { kind: "cond", c, t: d, f: base };
  }
  const l = r.weighted([
    [2, () => base],
    [ext, () => v("absent")],
    [ext, () => ({ kind: "optcall", fn: "absent", args: [genExpr(r, env, "num", 0)] })],
    [type === "str" ? 2 * ext : 0, () => ({ kind: "optcall", fn: "format", args: [genExpr(r, env, "num", 0)] })],
    [2, () => ({ kind: "cond", c: genExpr(r, env, "bool", 0), t: base, f: { kind: r.pick(["undefined", "null"]) } })],
  ])();
  return { kind: form, l, r: d };
}

// A container holding `base` and a new allocation, and an index that selects
// one of them (#307): `[x, { v: 0 }][i]`, `{ a: x, b: {} }[k]`, the index a
// constant or a ternary. Every index the program may take is in range.
function container(r, env, type, base, depth) {
  const fresh = literal(r, env, type, depth - 1);
  const [a, b] = r.chance(0.5) ? [base, fresh] : [fresh, base];
  const pickOne = (x, y) =>
    r.weighted([
      [1, () => x],
      [1, () => y],
      [2, () => ({ kind: "cond", c: genExpr(r, env, "bool", 0), t: x, f: y })],
    ])();
  if (r.chance(0.5)) return { obj: { kind: "arr", spread: null, items: [a, b] }, idx: pickOne(num(0), num(1)) };
  const key = (k) => ({ kind: "str", v: k });
  return { obj: { kind: "obj", spread: null, fields: [["a", a], ["b", b]] }, idx: pickOne(key("a"), key("b")) };
}

function literal(r, env, type, depth) {
  switch (type) {
    case "num": {
      const derived = env.reads.filter((x) => x.type === "obj" || x.type === "arr" || x.type === "str");
      if (derived.length && r.chance(0.2)) {
        const d = r.pick(derived);
        return { kind: "member", obj: d.e, prop: d.type === "obj" ? "v" : "length" };
      }
      return num(r.int(0, 3));
    }
    case "str":
      return { kind: "str", v: r.pick(["", "a", "x"]) };
    case "bool":
      return { kind: "bool", v: r.chance(0.5) };
    case "obj":
      return { kind: "obj", spread: null, fields: [["v", depth > 0 ? genExpr(r, env, "num", depth - 1) : num(0)]] };
    case "arr":
      return { kind: "arr", spread: null, items: [] };
  }
}

function genView(r, p, comp, env) {
  const children = [];
  const shown = env.reads.filter((x) => x.type === "num" || x.type === "str");
  if (shown.length) children.push({ kind: "text", e: r.pick(shown).e });
  const below = p.comps; // components declared so far
  const n = below.length ? r.weighted([[2, 0], [4, 1], [2, 2]]) : 0;
  for (let i = 0; i < n; i++) {
    const child = r.pick(below);
    // A prop with a default is passed, passed as `undefined`, or left out.
    const props = child.props.flatMap((pr) => {
      const given = pr.default ? r.pick(["value", "undefined", "omit"]) : "value";
      if (given === "omit") return [];
      return [[pr.name, given === "undefined" ? { kind: "undefined" } : propValue(r, env, pr)]];
    });
    children.push({
      kind: "child",
      comp: child.name,
      props,
      key: r.chance(0.1) ? genExpr(r, env, "num", 1) : null,
      cond: r.chance(0.15) ? genExpr(r, env, "bool", 1) : null,
    });
  }
  return { kind: "el", tag: "div", children };
}

function propValue(r, env, prop) {
  const type = prop.type;
  if (type !== "fn") return genExpr(r, env, type, 1);
  // A child may call its callback in its render.
  const setters = env.writers.filter((w) => w.type === "num" && w.kind !== "propfn" && !w.noRender);
  // A prop the parent may itself have left undefined goes only where the
  // child calls it through `?.`.
  const passthrough = env.writers.filter((w) => w.kind === "propfn" && (prop.optional || !w.optional));
  const c = r.weighted([
    [setters.length ? 4 : 0, "setter"],
    [setters.length ? 3 : 0, "arrow"],
    [env.fns.length ? 1 : 0, "cb"],
    [passthrough.length ? 1 : 0, "pass"],
    [1, "noop"],
    [prop.optional ? 2 : 0, "absent"],
  ]);
  switch (c) {
    case "absent":
      return { kind: "undefined" };
    case "setter":
      return v(r.pick(setters).name);
    case "arrow": {
      const w = r.pick(setters);
      const inner = { ...env, reads: [...env.reads, { e: v("x"), type: "num" }] };
      return { kind: "arrow", param: "x", body: { kind: "write", target: w.name, arg: genExpr(r, inner, "num", 1, false, "x"), wrap: "plain" } };
    }
    case "cb":
      return v(r.pick(env.fns));
    case "pass":
      return v(r.pick(passthrough).name);
    default:
      return { kind: "arrow", param: "x", body: { kind: "num", v: 0 } };
  }
}
