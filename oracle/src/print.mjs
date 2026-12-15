// Prints a program AST (gen.mjs) as TSX, one file or several (files.mjs). The
// printer is total on every tree the generator or the shrinker produces;
// whether the result runs is the runner's question, not the printer's.

import { joinFiles, ENTRY } from "./files.mjs";

const REACT = ["useState", "useEffect", "useLayoutEffect", "useReducer", "useMemo", "useCallback", "useRef", "useTransition", "useDeferredValue", "useSyncExternalStore", "useActionState", "useOptimistic", "useImperativeHandle"];
// The package the analyzer cannot see into (react-run.mjs).
const EXT = ["defer", "runNow", "format", "absent"];

const fileOf = (x) => x.file ?? ENTRY;

/**
 * Every helper and component goes to its `file` (default `App.tsx`), in
 * program order. A file's imports are read off its text: the generated names
 * are unique, so a name defined in another file and mentioned here is a use.
 */
export function printProgram(p) {
  const all = [...p.helpers, ...p.comps];
  const bare = all.map((x) => (x.kind === "comp" ? printComp(x, false) : printHelper(x, false)));
  const mentioned = (text, id) => new RegExp(`\\b${id}\\b`).test(text);
  // Exported when another file mentions it (and components as generated).
  const usedElsewhere = (x) => all.some((y, j) => fileOf(y) !== fileOf(x) && mentioned(bare[j], x.name));
  const items = all.map((x) => ({ x, text: x.kind === "comp" ? printComp(x, usedElsewhere(x)) : printHelper(x, usedElsewhere(x)) }));
  const names = [ENTRY, ...new Set(items.map((i) => fileOf(i.x)).filter((f) => f !== ENTRY))];
  const files = names.map((name) => {
    const body = items.filter((i) => fileOf(i.x) === name).map((i) => i.text);
    const text = body.join("\n\n");
    const mentions = (id) => mentioned(text, id);
    const imports = [];
    const react = REACT.filter(mentions);
    if (react.length) imports.push(`import { ${react.join(", ")} } from "react";`);
    const ext = EXT.filter(mentions);
    if (ext.length) imports.push(`import { ${ext.join(", ")} } from "ext";`);
    for (const other of names) {
      if (other === name) continue;
      const used = items.filter((i) => fileOf(i.x) === other && mentions(i.x.name)).map((i) => i.x.name);
      if (used.length) imports.push(`import { ${used.join(", ")} } from "./${other.replace(/\.tsx?$/, "")}";`);
    }
    return { name, text: [...(imports.length ? [imports.join("\n"), ""] : []), ...body.flatMap((b) => [b, ""])].join("\n") };
  });
  return joinFiles(files);
}

function printHelper(h, exported) {
  const ex = exported ? "export " : "";
  switch (h.kind) {
    case "bump":
      if (h.form === "arrow") return `${ex}const ${h.name} = (set, n) => set(${expr(h.arg)});`;
      return `${ex}function ${h.name}(set, n) {\n  ${h.form === "return" ? "return " : ""}set(${expr(h.arg)});\n}`;
    case "reducer":
      return `${ex}function ${h.name}(s, a) {\n  return ${expr(h.body)};\n}`;
    case "hook":
      return `${ex}function ${h.name}(init) {\n  const [v, setV] = useState(init);\n  return [v, setV];\n}`;
    case "yielder":
      return `${ex}function* ${h.name}(f) {\n  yield f;\n}`;
    case "box":
      return `${ex}const ${h.name} = (go) => ({ go });`;
    case "subscribe":
      return `${ex}const ${h.name} = () => () => {};`;
    case "kick": {
      const next = h.capped ? "Math.min(c + 1, 3)" : "c + 1";
      return `${ex}function ${h.name}(on?) {\n  const [k, setK] = useState(0);\n  useEffect(() => {\n    if (on) setK((c) => ${next});\n  });\n  return k;\n}`;
    }
    default:
      throw new Error(`print: helper ${h.kind}`);
  }
}

function printComp(c, usedElsewhere) {
  const param = (p) => (p.default ? `${p.name} = ${expr(p.default)}` : p.name);
  const params = c.props.length ? `{ ${c.props.map(param).join(", ")} }` : "";
  const lines = [`${c.exported || usedElsewhere ? "export " : ""}function ${c.name}(${params}) {`];
  for (const it of c.body) lines.push(indent(item(it), 1));
  const declared = (after) => (c.declarations ?? []).filter((d) => d.after === after).map((d) => indent(fnDeclaration(d), 1));
  lines.push(...declared(false), `  return ${jsx(c.view, 1)};`, ...declared(true), "}");
  return lines.join("\n");
}

const fnDeclaration = (d) => `function ${d.name}(${d.param}) ${block(d.body, 0)}`;

function item(it) {
  switch (it.kind) {
    case "state":
      return `const [${it.name}, ${it.setter}] = useState(${it.lazy ? `() => ${expr(it.init, ARROW_BODY)}` : expr(it.init)});`;
    case "custom":
      return `const [${it.name}, ${it.setter}] = ${it.hook}(${expr(it.init)});`;
    case "reducer":
      return `const [${it.name}, ${it.dispatch}] = useReducer(${it.reducer}, ${expr(it.init)});`;
    case "ref":
      return `const ${it.name} = useRef(${expr(it.init)});`;
    case "usetransition":
      return `const [${it.pending}, ${it.start}] = useTransition();`;
    case "deferred":
      return `const ${it.name} = useDeferredValue(${expr(it.value)});`;
    case "store":
      return `const ${it.name} = useSyncExternalStore(${it.subscribe ?? "() => () => {}"}, () => ${expr(it.snapshot, ARROW_BODY)});`;
    case "action":
      return `const [${it.name}, ${it.dispatch}, ${it.pending}] = useActionState(${it.action}, ${expr(it.init)});`;
    case "optimistic":
      return `const [${it.name}, ${it.add}] = useOptimistic(${expr(it.base)}, ${it.reducer});`;
    case "handle": {
      const body = [...it.body.map(stmt), "return {};"].map((s) => indent(s, 1)).join("\n");
      const tail = it.deps === null ? "" : `, ${deps(it.deps)}`;
      const call = `useImperativeHandle(${it.ref ?? "undefined"}, () => {\n${body}\n}${tail});`;
      return it.ref ? `const ${it.ref} = useRef(null);\n${call}` : call;
    }
    case "memo":
      return `const ${it.name} = useMemo(() => ${expr(it.body, ARROW_BODY)}, ${deps(it.deps)});`;
    case "callback":
      return `const ${it.name} = useCallback((${it.param}) => ${block(it.body, 0)}, ${deps(it.deps)});`;
    case "held":
      return held(it.via, it.name, `${it.box}((${it.param}) => ${block(it.body, 0)})`);
    case "alias":
      return `const ${it.name} = ${it.of};`;
    case "kick": {
      const [h, on] = [it.hook, expr(it.on)];
      const routed = {
        alias: `const ${h}Alias = ${h};\n${h}Alias(${on});`,
        call: `${h}.call(null, ${on});`,
        apply: `${h}.apply(null, [${on}]);`,
        bind: `const ${h}Bound = ${h}.bind(null, ${on});\n${h}Bound();`,
        table: `const ${h}Table = { k: ${h} };\n${h}Table.k(${on});`,
        local: `const ${h}Local = (on) => ${h}(on);\n${h}Local(${on});`,
      }[it.route];
      return `${h}();\n${routed}`;
    }
    case "local":
      return `const ${it.name} = ${expr(it.value)};`;
    case "effect": {
      const name = it.layout ? "useLayoutEffect" : "useEffect";
      const hook = it.cast ? `(${name} as any)` : name;
      const body = [...it.body.map(stmt)];
      if (it.cleanup) body.push(`return () => ${block(it.cleanup, 0)};`);
      const text = body.length ? `{\n${body.map((s) => indent(s, 1)).join("\n")}\n}` : "{}";
      return it.deps === null ? `${hook}(() => ${text});` : `${hook}(() => ${text}, ${deps(it.deps)});`;
    }
    default:
      return stmt(it);
  }
}

/** The function `name` the hook `via` keeps from the call `made` in its argument (#561). */
function held(via, name, made) {
  switch (via) {
    case "ref":
      return `const { go: ${name} } = useRef(${made}).current;`;
    case "state":
      return `const [{ go: ${name} }] = useState(${made});`;
    case "reducer":
      return `const [{ go: ${name} }] = useReducer((s) => s, ${made});`;
    case "callback":
      return `const ${name} = useCallback(${made}.go, []);`;
    default:
      throw new Error(`print: held ${via}`);
  }
}

function deps(d) {
  return d === null ? "undefined" : `[${d.map(expr).join(", ")}]`;
}

function block(stmts, depth) {
  if (!stmts.length) return "{}";
  return `{\n${stmts.map((s) => indent(stmt(s), depth + 1)).join("\n")}\n${"  ".repeat(depth)}}`;
}

function arg(a) {
  if (a.kind === "updater") return `(${a.param}) => ${expr(a.body, ARROW_BODY)}`;
  return expr(a);
}

export function stmt(s) {
  switch (s.kind) {
    case "write": {
      const call = writeCall(s);
      switch (s.wrap) {
        case "plain":
          return `${call};`;
        case "and":
          return `${expr(s.cond)} && ${call};`;
        case "ternary":
          return `${expr(s.cond)} ? ${call} : null;`;
        case "timeout":
          return `setTimeout(() => ${call}, ${s.delay ?? 0});`;
        case "then":
          return `Promise.resolve().then(() => ${call});`;
        case "iife":
          return `(() => ${call})();`;
        case "defer":
        case "runNow":
          return `${s.wrap}${opt(s.wrapOptional)}(() => ${call});`;
        case "optarg":
          return `${s.via}?.(${call});`;
        case "yield":
          return `for (const f of ${s.via}(${s.target})) ${writeCall({ ...s, target: "f" })};`;
        case "eval":
          return `eval(${JSON.stringify(call)});`;
        case "implicit":
          return implicitly(s.via, `${call};`);
        default:
          throw new Error(`print: wrap ${s.wrap}`);
      }
    }
    // A helper of the `return` form is called at an operand, where the
    // lowering does not splice it: the call runs its body (#485).
    case "helpercall":
      return `${s.operand ? "0 + " : ""}${s.helper}(${s.target}, ${expr(s.arg)});`;
    case "call":
      return `${callCall(s)};`;
    case "transition":
      return `${s.start}(() => ${block(s.body, 0)});`;
    case "if":
      return s.else.length
        ? `if (${expr(s.cond)}) ${block(s.then, 0)} else ${block(s.else, 0)}`
        : `if (${expr(s.cond)}) ${block(s.then, 0)}`;
    case "fnblock":
      return block([{ kind: "raw", text: `${s.name}(${expr(s.arg)});` }, { kind: "raw", text: fnDeclaration({ ...s, param: "x" }) }], 0);
    case "refset":
      return `${s.ref}.current = ${expr(s.value)};`;
    case "shadow":
      return block([{ kind: "raw", text: `const ${s.name} = ${expr(s.value)};` }, ...s.body], 0);
    case "trylet": {
      const thrown = s.cond ? `if (${expr(s.cond)}) throw 0;` : "throw 0;";
      const attempt = `try {\n  t = ${expr(s.value)};\n  ${thrown}\n} catch ${block(s.body, 0)}`;
      return `{\n${indent(`let t = ${expr(s.init)};`, 1)}\n${indent(attempt, 1)}\n}`;
    }
    case "evallet": {
      const write = JSON.stringify(`t = ${expr(s.value)}`);
      const run = s.cond ? `if (${expr(s.cond)}) eval(${write});` : `eval(${write});`;
      return block([{ kind: "raw", text: `let t = ${expr(s.init)};` }, { kind: "raw", text: run }, ...s.body], 0);
    }
    case "implicitlet": {
      const write = `t = ${expr(s.value)};`;
      const run = implicitly(s.via, s.cond ? `if (${expr(s.cond)}) ${write}` : write);
      return block([{ kind: "raw", text: `let t = ${expr(s.init)};` }, { kind: "raw", text: run }, ...s.body], 0);
    }
    case "laterlet": {
      const run = s.cond ? `{\n  if (${expr(s.cond)}) ${block(s.body, 1)}\n}` : block(s.body, 0);
      return block([{ kind: "raw", text: `let t = ${expr(s.init)};` }, { kind: "raw", text: later(s.via, run, `t = ${expr(s.value)};`) }], 0);
    }
    case "twicelet": {
      const run = s.cond ? `{\n  if (${expr(s.cond)}) ${block(s.body, 1)}\n}` : block(s.body, 0);
      return block([{ kind: "raw", text: twice(s.via, run, expr(s.init), expr(s.value)) }], 0);
    }
    case "incr":
      return block([{ kind: "raw", text: `let u: any = ${expr(s.init)};` }, { kind: "raw", text: `const w = ${s.op};` }, ...s.body], 0);
    case "raw":
      return s.text;
    default:
      throw new Error(`print: stmt ${s.kind}`);
  }
}

/** A closure running the block `run`, created before `write` and run after it (#531). */
function later(via, run, write) {
  switch (via) {
    case "then":
      return `Promise.resolve().then(() => ${run});\n${write}`;
    case "microtask":
      return `queueMicrotask(() => ${run});\n${write}`;
    case "await":
      return `(async () => {\n  await 0;\n  ${run}\n})();\n${write}`;
    case "generator":
      return `const g = (function* () {\n  ${run}\n  yield 0;\n})();\n${write}\ng.next();`;
    case "call":
      return `const k = () => ${run};\n${write}\nk();`;
    case "throw":
      return `const k = () => ${run};\n${write}\ntry {\n  throw k;\n} catch (e: any) {\n  e();\n}`;
    case "raise":
      return `const k = () => ${run};\nconst raise = (e: any) => {\n  throw e;\n};\n${write}\ntry {\n  raise({ k });\n} catch ({ k: c }: any) {\n  c();\n}`;
    default:
      throw new Error(`print: later ${via}`);
  }
}

/**
 * The block `run`, reading as `t` what the first of two calls of one function
 * was given, after the second call was given `other` (#553).
 */
function twice(via, run, first, other) {
  const calls = `const a = mk(${first});\nmk(${other});`;
  switch (via) {
    case "closure":
      return `const mk = (t: any) => () => ${run};\n${calls}\na();`;
    case "curried":
      return `const mk = (t: any) => () => () => ${run};\n${calls}\na()();`;
    case "object":
      return `const mk = (t: any) => ({ t });\n${calls}\nconst { t } = a;\n${run}`;
    case "array":
      return `const mk = (t: any) => [t];\n${calls}\nconst [t] = a;\n${run}`;
    case "instance":
      return `class K {\n  t: any;\n  constructor(t: any) {\n    this.t = t;\n  }\n}\nconst mk = (t: any) => new K(t);\n${calls}\nconst { t } = a;\n${run}`;
    default:
      throw new Error(`print: twice ${via}`);
  }
}

/** A statement that runs `code` in a call the language makes (#530). */
function implicitly(via, code) {
  const iterable = (ret) => `({ [Symbol.iterator]() { ${code} return [${ret}][Symbol.iterator](); } } as any)`;
  switch (via) {
    case "forof":
      return `for (const _ of ${iterable("")}) void _;`;
    case "next":
      return `for (const _ of ({ [Symbol.iterator]: () => ({ next: () => { ${code} return { done: true, value: 0 }; } }) } as any)) void _;`;
    case "spread":
      return `void [...${iterable("")}];`;
    case "pattern":
      return `{ const [_] = ${iterable("0")}; void _; }`;
    case "instanceof":
      return `void ({} instanceof ({ [Symbol.hasInstance]: () => { ${code} return false; } } as any));`;
    case "new":
      return `new (function () { ${code} } as any)();`;
    case "static":
      return `void class { static { ${code} } };`;
    case "getter":
      return `void { ...{ get g() { ${code} return 0; } } };`;
    case "extends":
      return `new (class extends (() => class { constructor() { ${code} } })() {})();`;
    case "using":
      return `{ using _d = { [Symbol.dispose]() { ${code} } } as any; void _d; }`;
    default:
      throw new Error(`print: implicit ${via}`);
  }
}

// `f?.(x)` for an optional call, `f(x)` otherwise.
const opt = (optional) => (optional ? "?." : "");
const writeCall = (s) => {
  const target = s.cast === "callee" ? `(${s.target} as any)` : s.target;
  const value = s.cast === "arg" ? `(${arg(s.arg)}) as any` : arg(s.arg);
  return `${target}${opt(s.optional)}(${value})`;
};
const callCall = (s) => `${s.target}${opt(s.optional)}(${expr(s.arg)})`;

// The context of a concise arrow body, where a leading `{` would open a block.
const ARROW_BODY = -1;
const PREC = { "||": 1, "&&": 2, "===": 3, "!==": 3, "<": 4, ">": 4, "+": 5, "-": 5, "*": 6, "%": 6 };

export function expr(e, ctx = 0) {
  switch (e.kind) {
    case "num":
      return String(e.v);
    case "str":
      return JSON.stringify(e.v);
    case "bool":
      return String(e.v);
    case "null":
      return "null";
    case "undefined":
      return "undefined";
    case "var":
      return e.name;
    case "member":
      return `${expr(e.obj, 9)}.${e.prop}`;
    case "bin": {
      const p = PREC[e.op];
      const s = `${expr(e.l, p)} ${e.op} ${expr(e.r, p + 1)}`;
      return p < ctx ? `(${s})` : s;
    }
    case "coalesce": {
      // Parenthesized beside `&&` / `||` (which `??` may not mix with), as an
      // operand, and as a concise arrow body.
      const s = `${expr(e.l, 3)} ?? ${expr(e.r, 3)}`;
      return ctx > 1 || ctx === ARROW_BODY ? `(${s})` : s;
    }
    case "or": {
      // Parenthesized as an operand (beside `??` it must be), and as a
      // concise arrow body.
      const s = `${expr(e.l, 3)} || ${expr(e.r, 3)}`;
      return ctx > 1 || ctx === ARROW_BODY ? `(${s})` : s;
    }
    case "index": {
      // `{ a: x }["a"]` as a concise arrow body would open a block.
      const s = `${expr(e.obj, 9)}[${expr(e.idx)}]`;
      return ctx === ARROW_BODY ? `(${s})` : s;
    }
    case "optcall":
      return `${e.fn}?.(${e.args.map((a) => expr(a)).join(", ")})`;
    case "not":
      return `!${expr(e.e, 8)}`;
    case "cond": {
      const s = `${expr(e.c, 1)} ? ${expr(e.t)} : ${expr(e.f)}`;
      return ctx > 0 ? `(${s})` : s;
    }
    case "fcall":
      return `${e.fn}(${e.args.map((a) => expr(a)).join(", ")})`;
    case "obj": {
      const parts = [];
      if (e.spread) parts.push(`...${expr(e.spread, 9)}`);
      for (const [k, v] of e.fields) parts.push(`${k}: ${expr(v)}`);
      const s = `{ ${parts.join(", ")} }`;
      return ctx === ARROW_BODY ? `(${s})` : s;
    }
    case "arr":
      return `[${[...(e.spread ? [`...${expr(e.spread, 9)}`] : []), ...e.items.map((x) => expr(x))].join(", ")}]`;
    case "arrow":
      return `(${e.param}) => ${e.body.kind === "obj" ? expr(e.body, ARROW_BODY) : stmtExprBody(e.body)}`;
    default:
      throw new Error(`print: expr ${e.kind}`);
  }
}

function stmtExprBody(s) {
  // An inline handler prop: `(v) => setN(v + 1)`, a write without its `;`.
  if (s.kind === "write" && s.wrap === "plain") return writeCall(s);
  if (s.kind === "call") return callCall(s);
  return expr(s);
}

function jsx(v, depth) {
  const kids = v.children.map((ch) => {
    if (ch.kind === "text") return `{${expr(ch.e)}}`;
    const props = ch.props
      .filter(([k]) => k !== "children")
      .map(([k, e]) => ` ${k}={${expr(e)}}`)
      .join("");
    const key = ch.key ? ` key={${expr(ch.key)}}` : "";
    // A `children` prop is written as the element's JSX child (#440).
    const child = ch.props.find(([k]) => k === "children");
    const el = child
      ? `<${ch.comp}${key}${props}>{${expr(child[1])}}</${ch.comp}>`
      : `<${ch.comp}${key}${props} />`;
    return ch.cond ? `{${expr(ch.cond, 2)} && ${el}}` : el;
  });
  if (!kids.length) return `<${v.tag} />`;
  const pad = "  ".repeat(depth + 1);
  return `(\n${pad}<${v.tag}>\n${kids.map((k) => pad + "  " + k).join("\n")}\n${pad}</${v.tag}>\n${"  ".repeat(depth)})`;
}

function indent(text, n) {
  const pad = "  ".repeat(n);
  return text
    .split("\n")
    .map((l) => (l ? pad + l : l))
    .join("\n");
}
