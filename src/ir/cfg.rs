use std::collections::BTreeMap;

use crate::ir::{expr::Expr, stmt::Stmt, types::BlockId};

#[derive(Debug, Clone)]
pub struct BasicBlock {
    pub id: BlockId,
    pub stmts: Vec<Stmt>,
    pub term: Terminator,
}

impl BasicBlock {
    /// Apply `f` to every top-level expression of the block: each
    /// statement's operands ([`Stmt::for_each_expr`]), then the `Return` or
    /// `Branch` terminator's expression.
    pub fn for_each_expr<'a>(&'a self, f: &mut impl FnMut(&'a Expr)) {
        for stmt in &self.stmts {
            stmt.for_each_expr(f);
        }
        match &self.term {
            Terminator::Return(e, _) | Terminator::Branch { cond: e, .. } => f(e),
            Terminator::Jump(_) | Terminator::Unreachable => {}
        }
    }

    /// [`Self::for_each_expr`], mutably — the same expressions.
    pub fn for_each_expr_mut(&mut self, f: &mut impl FnMut(&mut Expr)) {
        for stmt in &mut self.stmts {
            stmt.for_each_expr_mut(f);
        }
        match &mut self.term {
            Terminator::Return(e, _) | Terminator::Branch { cond: e, .. } => f(e),
            Terminator::Jump(_) | Terminator::Unreachable => {}
        }
    }
}

#[derive(Debug, Clone)]
pub enum Terminator {
    Jump(BlockId),
    Branch {
        cond: Expr,
        then_: BlockId,
        else_: BlockId,
        /// Where the condition is evaluated in the source (None for
        /// synthetic branches and manual-IR tests).
        span: Option<crate::ir::SourceRange>,
        /// The nullish test of an optional chain link (`a?.b.c(x)`, #301):
        /// `cond` tests the receiver the link reads right after, in the
        /// `else_` side. The test is part of reading the chain, so a walk
        /// that collects *which paths* a body reads takes that read (`a.b.c`)
        /// and not the bare receiver; the condition's value is `cond`, as
        /// for any branch.
        chain_link: bool,
    },
    /// The returned value, and where the `return` is in the source (`None` for
    /// the implicit fall-through return, synthetic returns and manual-IR
    /// tests). A hook reached only through a return (`return useMemo(…)`, #4)
    /// takes this position as its call site.
    Return(Expr, Option<crate::ir::SourceRange>),
    Unreachable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EdgeKind {
    Unconditional,
    IfTrue,
    IfFalse,
    Back,
    /// The split at an `await` (#117, ADR-035). Control is the same — the edge
    /// is unconditional — but the successor runs on a later turn of the event
    /// loop, so `sync_phase`'s "lexis = execution, provably" stops holding
    /// across it. Consumers ask [`CFG::post_await_blocks`] rather than reading
    /// this variant directly.
    Await,
    /// The resumption of a generator at a `yield` (#531): unconditional, the
    /// successor running when the consumer next drives the generator, after
    /// whatever code it ran in between.
    Resume,
    /// A side of a branch on ⊤ that is taken once per program run, not per
    /// render (#344): the closure a module-time call returned, when it is one
    /// of several (`if (debug) return a; return b;`). Every analysis reads it
    /// as the branch it is — a join over the sides, a meet for must facts —
    /// except the question whether a hook may be skipped on some render
    /// (`ExitDominance`), which takes the side the hook is on. Losing the
    /// marker only costs that precision.
    RunChoice,
}

#[derive(Debug, Clone)]
pub struct Edge {
    pub from: BlockId,
    pub to: BlockId,
    pub kind: EdgeKind,
}

/// The block map is a [`BTreeMap`], not a `HashMap`, on purpose: every walk
/// over `blocks` then visits them in ascending [`BlockId`] — i.e. lowering
/// order — so a pass that picks a *representative* block (the first setter
/// call site of a witness, say) reports the same one on every run. Under a
/// `HashMap` that choice followed the per-process hash seed and diagnostics
/// were not reproducible.
#[derive(Debug, Clone)]
pub struct CFG {
    pub entry: BlockId,
    pub blocks: BTreeMap<BlockId, BasicBlock>,
    pub edges: Vec<Edge>,
    /// Whether a `new` of the function runs this body: it throws before that
    /// for a function known to be no constructor, an arrow, a method, an
    /// `async` function or a generator (#540).
    pub constructs: bool,
}

impl CFG {
    /// The same CFG with every block id moved up by `by`: its blocks, the
    /// targets of their terminators, its edges and its entry.
    pub fn shifted(self, by: BlockId) -> CFG {
        let blocks = self
            .blocks
            .into_values()
            .map(|mut b| {
                b.id += by;
                match &mut b.term {
                    Terminator::Jump(t) => *t += by,
                    Terminator::Branch { then_, else_, .. } => {
                        *then_ += by;
                        *else_ += by;
                    }
                    Terminator::Return(..) | Terminator::Unreachable => {}
                }
                (b.id, b)
            })
            .collect();
        let edges = self
            .edges
            .into_iter()
            .map(|e| Edge {
                from: e.from + by,
                to: e.to + by,
                kind: e.kind,
            })
            .collect();
        CFG {
            entry: self.entry + by,
            blocks,
            edges,
            constructs: self.constructs,
        }
    }

    /// Apply `f` to every TOP-LEVEL expression of the CFG: statement
    /// right-hand sides / expression statements, plus `Return` and `Branch`
    /// terminator expressions. Companion of [`crate::ir::expr::Expr::for_each_child`]
    /// for walkers that scan whole bodies. Blocks are visited in id order.
    pub fn for_each_expr<'a>(&'a self, f: &mut impl FnMut(&'a crate::ir::expr::Expr)) {
        for block in self.blocks.values() {
            block.for_each_expr(f);
        }
    }

    /// Blocks whose execution is separated from the entry by at least one
    /// `await` in THIS body (#117).
    ///
    /// The reachable closure from every `Await` edge's target, so a loop whose
    /// body awaits marks its own header — the second iteration does run after a
    /// suspension. Empty for a body with no `await`, which is the common case
    /// and costs one `edges` scan to find out.
    ///
    /// Nested function bodies are separate CFGs and answer for themselves: an
    /// `await` in a callback does not defer the caller's later statements.
    pub fn post_await_blocks(&self) -> std::collections::HashSet<BlockId> {
        let mut out = std::collections::HashSet::new();
        let seeds: Vec<BlockId> = self
            .edges
            .iter()
            .filter(|e| e.kind == EdgeKind::Await)
            .map(|e| e.to)
            .collect();
        if seeds.is_empty() {
            return out;
        }
        let succs = self.successor_map();
        let mut queue: std::collections::VecDeque<BlockId> = seeds.into_iter().collect();
        while let Some(b) = queue.pop_front() {
            if !out.insert(b) {
                continue;
            }
            for &succ in succs.get(&b).into_iter().flatten() {
                if !out.contains(&succ) {
                    queue.push_back(succ);
                }
            }
        }
        out
    }

    /// Blocks reachable from [`Self::entry`] by following edges.
    ///
    /// Splicing and `if`/`else` lowering both leave orphan blocks behind (a
    /// join whose every predecessor returned, an inlined body after a `throw`),
    /// so "every block of the CFG" and "every block that can execute" are not
    /// the same set. Anything quantifying over program points — exits above
    /// all — must use this one.
    pub fn reachable_blocks(&self) -> std::collections::HashSet<BlockId> {
        let succs = self.successor_map();
        let mut seen = std::collections::HashSet::new();
        let mut stack = vec![self.entry];
        while let Some(id) = stack.pop() {
            if !seen.insert(id) {
                continue;
            }
            stack.extend(succs.get(&id).into_iter().flatten().copied());
        }
        seen
    }

    /// Every block's successors, in edge order, built in one scan of
    /// `edges`. [`Self::successors`] scans every edge per call, so a walk
    /// asking it once per block is quadratic in the body's size: a walk over
    /// the whole CFG reads this index instead.
    pub fn successor_map(&self) -> std::collections::HashMap<BlockId, Vec<BlockId>> {
        let mut out: std::collections::HashMap<BlockId, Vec<BlockId>> =
            std::collections::HashMap::new();
        for edge in &self.edges {
            out.entry(edge.from).or_default().push(edge.to);
        }
        out
    }

    /// [`Self::successor_map`] for predecessors, in edge order.
    pub fn predecessor_map(&self) -> std::collections::HashMap<BlockId, Vec<BlockId>> {
        let mut out: std::collections::HashMap<BlockId, Vec<BlockId>> =
            std::collections::HashMap::new();
        for edge in &self.edges {
            out.entry(edge.to).or_default().push(edge.from);
        }
        out
    }

    pub fn successors(&self, block_id: BlockId) -> Vec<BlockId> {
        self.edges
            .iter()
            .filter(|edge| edge.from == block_id)
            .map(|edge| edge.to)
            .collect()
    }

    pub fn predecessors(&self, block_id: BlockId) -> Vec<BlockId> {
        self.edges
            .iter()
            .filter(|edge| edge.to == block_id)
            .map(|edge| edge.from)
            .collect()
    }

    /// Every block reachable from the entry, in reverse post-order: a block
    /// comes after each of its forward predecessors. Successors are visited
    /// in edge order, so the order is deterministic. Iterative, so a long
    /// body cannot overflow the stack.
    pub fn rpo(&self) -> Vec<BlockId> {
        let mut visited = std::collections::HashSet::from([self.entry]);
        let mut post = Vec::new();
        let map = self.successor_map();
        let succs = |b: BlockId| {
            map.get(&b)
                .into_iter()
                .flatten()
                .rev()
                .copied()
                .collect::<Vec<_>>()
        };
        let mut stack = vec![(self.entry, succs(self.entry))];
        while let Some((bid, pending)) = stack.last_mut() {
            match pending.pop() {
                Some(next) => {
                    if visited.insert(next) {
                        stack.push((next, succs(next)));
                    }
                }
                None => {
                    post.push(*bid);
                    stack.pop();
                }
            }
        }
        post.reverse();
        post
    }

    /// [`Self::rpo`] with each loop's blocks together, its header first and
    /// what follows the loop after all of them: a weak topological order.
    /// Plain RPO does not ensure it — the body edge of a loop header is
    /// visited first, so the code after the loop ranks before the loop's
    /// body. A loop is a `Back` edge's target with the blocks that reach the
    /// edge's source without passing it; a block is keyed by the RPO indices
    /// of the headers of the loops holding it, outermost first, then its own.
    pub fn loop_nested_order(&self) -> Vec<BlockId> {
        use std::collections::{HashMap, HashSet};
        let rpo = self.rpo();
        let index: HashMap<BlockId, usize> = rpo.iter().enumerate().map(|(i, b)| (*b, i)).collect();
        let preds = self.predecessor_map();
        let mut loops: HashMap<BlockId, HashSet<BlockId>> = HashMap::new();
        for edge in &self.edges {
            let (EdgeKind::Back, Some(&header)) = (&edge.kind, index.get(&edge.to)) else {
                continue;
            };
            let blocks = loops.entry(edge.to).or_default();
            blocks.insert(edge.to);
            let mut work = vec![edge.from];
            while let Some(b) = work.pop() {
                if index.get(&b).is_some_and(|&i| i > header) && blocks.insert(b) {
                    work.extend(preds.get(&b).into_iter().flatten().copied());
                }
            }
        }
        let mut headers: HashMap<BlockId, Vec<usize>> = HashMap::new();
        for (header, blocks) in &loops {
            for b in blocks {
                headers.entry(*b).or_default().push(index[header]);
            }
        }
        let mut order = rpo;
        order.sort_by_cached_key(|b| {
            let mut key = headers.remove(b).unwrap_or_default();
            key.sort_unstable();
            key.push(index[b]);
            key
        });
        order
    }

    /// Structural well-formedness, for `debug_assert!` after a transformation
    /// that rewrites blocks and edges (splicing, remapping).
    ///
    /// Returns the first violation as prose, or `Ok(())`. Three things have to
    /// hold for the engine to see the whole program:
    ///
    /// 1. The entry block exists — without it nothing is analysed at all.
    /// 2. Every terminator target names a block that exists — a dangling target
    ///    is code the fixpoint silently never enters.
    /// 3. Every terminator target also has an edge. `successors` reads `edges`,
    ///    not terminators, so a target with no edge is invisible to the
    ///    worklist even though the block is there.
    ///
    /// Cheap enough to run under `debug_assert!` but linear in edges per block,
    /// so it stays out of release builds.
    pub fn validate(&self) -> Result<(), String> {
        if !self.blocks.contains_key(&self.entry) {
            return Err(format!("entry block {} is missing", self.entry));
        }
        for edge in &self.edges {
            if !self.blocks.contains_key(&edge.from) {
                return Err(format!("edge from missing block {}", edge.from));
            }
            if !self.blocks.contains_key(&edge.to) {
                return Err(format!("edge to missing block {}", edge.to));
            }
        }
        for (&id, block) in &self.blocks {
            if block.id != id {
                return Err(format!("block keyed {} reports id {}", id, block.id));
            }
            let targets: Vec<BlockId> = match &block.term {
                Terminator::Jump(t) => vec![*t],
                Terminator::Branch { then_, else_, .. } => vec![*then_, *else_],
                Terminator::Return(..) | Terminator::Unreachable => vec![],
            };
            for t in targets {
                if !self.blocks.contains_key(&t) {
                    return Err(format!("block {id} targets missing block {t}"));
                }
                if !self.edges.iter().any(|e| e.from == id && e.to == t) {
                    return Err(format!("block {id} targets {t} with no edge"));
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edges_only(edges: &[(BlockId, BlockId, EdgeKind)]) -> CFG {
        CFG {
            entry: 0,
            blocks: BTreeMap::new(),
            edges: edges
                .iter()
                .map(|(from, to, kind)| Edge {
                    from: *from,
                    to: *to,
                    kind: kind.clone(),
                })
                .collect(),
            constructs: true,
        }
    }

    /// `while (a) {}; while (b) { while (c) {} }; return`: lowering lists a
    /// header's body edge first, so RPO ranks what follows each loop before
    /// its body; the loop-nested order keeps every loop together.
    #[test]
    fn loop_nested_order_runs_each_loop_before_what_follows_it() {
        use EdgeKind::*;
        let cfg = edges_only(&[
            (0, 1, Unconditional),
            (1, 2, IfTrue),
            (1, 3, IfFalse),
            (2, 1, Back),
            (3, 4, Unconditional),
            (4, 5, IfTrue),
            (4, 7, IfFalse),
            (5, 6, IfTrue),
            (5, 8, IfFalse),
            (6, 5, Back),
            (8, 4, Back),
        ]);
        assert_eq!(cfg.rpo(), vec![0, 1, 3, 4, 7, 5, 8, 6, 2]);
        assert_eq!(cfg.loop_nested_order(), vec![0, 1, 2, 3, 4, 5, 6, 8, 7]);
    }
}
