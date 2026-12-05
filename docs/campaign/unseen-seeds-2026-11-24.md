# Unseen fuzz seeds — 2026-11-24

CI replays seed 1 only, and the seeds used during the false-negative campaign
(#225) are small numbers (1–41 and a few others). This run asks whether the
"0 false negatives" result transfers to seeds the analyzer was never tuned on.

## Method

- Binary: `main` at 1bb4def, `cargo build --release --locked`. Oracle: react and
  react-dom 19.3.1, jsdom 30.1.3, Node 26.13.1 (CI uses Node 22).
- 200 seeds drawn at random in [10⁸, 10⁹), each 1,000 programs:
  `node oracle/bin/oracle.mjs fuzz --seed S --count 1000 --jobs 10 --shrink`.
  A seed was kept only if its 1,000 generator states (`seed × 1000003 + i`,
  mod 2³²) overlap neither each other nor any state of seeds 0–3000 up to
  index 20,000, so no program of an earlier run is replayed.
- Every violation was re-run alone (`oracle run`) and reproduced; it was then
  reduced by hand and re-run against the head of the stacked PRs (#396,
  8db74a0).

Seeds, first batch (40):

```
668537553 885794979 136237558 902067273 566555782 296656391 116625344 936662407 
774815743 875813750 314546074 365190706 775961298 246579621 169423951 537567362 
224270334 946324696 141234065 277178321 426204161 351439869 582463241 544924135 
810897641 418622220 225762534 559530010 792247648 697643195 421042228 841682253 
341632522 294848377 868548159 301226749 983564435 677074565 928709086 368200053
```

Second batch (160):

```
263920003 843665637 548681568 372306159 932210333 480745963 591292598 343032419 
283003464 232092568 493488659 456715870 730648554 876377910 161740063 441415890 
445034901 581512294 131952147 861991309 681218544 697363203 388024144 403491312 
737166193 281588466 313098780 827664306 287130071 365154202 812599137 853540576 
633779763 920184107 663545261 680746055 999801287 585566125 529628760 248449019 
182476621 508790870 250789009 701526706 515732983 904919745 578424641 789687936 
906671910 669012309 203256520 259950070 898078519 469597314 194977497 260333554 
873417858 299805118 223516394 987054698 488778966 905613852 565506451 412468482 
173284266 752855582 961734995 721241277 963325701 829785599 214742187 980744220 
635994162 559963556 586236177 678028672 478963769 897555025 584967069 171505948 
265042514 339018721 787650321 715488007 862875978 154511662 936523555 184577441 
457292971 424140221 580215360 758703809 716658294 228655731 188946809 691726726 
594823936 788597909 657535760 784771536 577442207 658122033 544891454 324887253 
713184081 433436476 401187392 995476974 202631343 514754561 259059378 614007072 
628894964 261621300 287508154 615193031 205598677 956192847 193847849 601420966 
195105728 199317060 950210956 264395696 663995010 432898843 847500285 362129911 
409596907 882588255 475094011 609765750 771376598 145955862 496677051 335920827 
474452032 546117400 743383205 566460326 616292668 898996716 511674890 798497216 
254968043 495376428 195826836 345159260 679628258 533906540 608680396 603026816 
250837523 270334059 230921875 481636901 250493441 627435448 682947778 150991883
```

## Result

200,000 programs, 0 `invalid`, 0 `parse-error`:

| | fn | error-unsound | tp | fp | tn | perpetual |
|---|---:|---:|---:|---:|---:|---:|
| 40 seeds | 2 | 2 | 14,465 | 11,914 | 12,383 | 1,234 |
| 160 seeds | 14 | 4 | 58,462 | 46,975 | 49,193 | 5,352 |
| **200 seeds** | **16** | **6** | 72,927 | 58,889 | 61,576 | 6,586 |

20 of the 200 seeds have at least one violation. 16 false negatives in 200,000
programs is 0.08 per 1,000, against 22–24 per 1,000 before #225; loop-claim
precision is 55.3 % (53.2 % on seed 1).

| Class | fn | error-unsound | Case | Stack head |
|---|---:|---:|---|---|
| A. A parent's `useCallback` that writes its state, called by a child (render or effect) | 11 | | `use-callback-setter-prop-in-child-{render,effect}` (#320) | fixed (c75d217) |
| B. A functional updater under a guard in render: `if (!s) setS((p) => 0)` | 3 | | `guarded-updater-in-render` | **not fixed** |
| C. A deferred write through a constant-test ternary beside a `{0 && <C />}` child | 2 | | `constant-ternary-deferred-write-beside-dead-child` | fixed |
| D. A memo over `[a prop the parent builds once, a state]` certified as fresh | | 1 | `memo-over-parent-literal-and-state-dep` | **not fixed** |
| E. A same-value write in an IIFE beside a `{true && <C />}` child | | 1 | `iife-same-value-write-beside-conditional-child` | fixed |
| F. A child writing the parent's current value during render (React bails out) | | 3 | `cross-setter-same-value-in-child-render` | **not fixed** |
| G. A cross-component write from a child that is never mounted (`{p0 && <C0 …/>}`) | | 1 | `cross-setter-in-unmounted-child` | fixed |

The eight cases are in `oracle/cases/`. Since the stack was merged (`main` at
872b016), A, C, E and G pass as regression cases; B, D and F keep their
`known` line. `fresh-seeds-2026-11-25.md` measures 872b016 on 200 new seeds.
