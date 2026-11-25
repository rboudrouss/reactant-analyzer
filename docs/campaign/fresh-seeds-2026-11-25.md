# Fresh fuzz seeds on main — 2026-11-25

The unseen-seed run of 2026-11-24 (`unseen-seeds-2026-11-24.md`) measured
1bb4def. The #300–#396 stack is now merged (`main` at 872b016), and those 200
seeds were used to check it, so this run draws 200 new ones.

## Method

- Binary: `main` at 872b016, `cargo build --release --locked`. Oracle: the
  same commit's (react and react-dom 19.3.1, jsdom 30.1.3), Node 26.13.1 (CI
  uses Node 22).
- `node oracle/bin/oracle.mjs fuzz --seed S --count 1000 --jobs 12 --shrink`
  for each of 200 seeds drawn at random in [10⁸, 10⁹). No seed shares a
  generator state (`seed × 1000003 + i`, mod 2³²) with another, with the 200
  seeds of 2026-11-24 (× 1,000) or with seeds 0–3000 (× 20,000).
- The generator changed in the stack (`oracle/src/gen.mjs`: optional calls
  #301, `??`/`||`/`?:` fallbacks #304, element reads #307, allocating prop
  defaults), so the same seed is not the same program as on 1bb4def. To compare
  binaries on the same programs, the 1bb4def binary was also run on these
  200,000 programs (`REACTANT_BIN`, oracle of 872b016, same React verdict on
  every program).
- Every violation was re-run alone (`oracle run`) and reduced by hand.

Seeds:

```
783817581 456746795 689250690 416407687 170894619 392435652 578231819 908085366
823305124 604285708 858451812 220448870 964264751 226919583 225586748 145512030
179613380 351693780 536581415 607826817 556266457 204987640 987904086 110161504
794854357 329032922 901071047 153789459 675720539 281769430 621902528 550990314
680250907 359082069 432388382 506709053 529335444 797284116 827545989 659110438
809633302 479801038 111630844 361843659 625514646 549628938 101691253 201936129
821547291 350390968 590880213 175245634 789321632 776253209 434868163 232422480
448284054 744441413 180039266 194261273 731600464 676609815 220869013 170552492
660220471 338005790 593922001 108246560 412890652 743749367 555507343 595357898
748710737 963221509 573957776 383771241 133894101 240053246 678654186 671292493
101533164 727251750 954046024 165182003 700358666 743503687 578773871 650895520
717773215 527397716 408837734 884157056 210657794 175499620 869469547 164889310
860538663 627333755 787677586 707929450 281444109 702803918 170928031 366574358
546538054 278210690 478444509 473151729 229918424 669581185 156810880 951345659
260299294 476730046 839609757 519561661 918731404 636211511 234030452 129496942
537643716 625091770 154031697 396981557 263706657 281388277 104445866 256436215
117270189 976822653 176164275 391922539 824092988 869559832 272963026 483039489
378629719 497431984 549057147 296664443 517233649 919981588 176259590 928083889
239634221 276530603 393415589 832148435 704593676 862087394 611385034 708348274
422558049 909210525 769535739 255250190 214424441 817109225 252570440 123645503
299630103 106431928 397149012 577154961 772193119 662039361 132548445 416719889
598182475 224949345 312924881 827204616 502890289 452172085 177342127 737385060
773740729 483305174 311695471 543415436 701562253 190245440 846372872 229231635
235601119 111080022 898564155 879046884 650807967 721612081 376633288 479168466
139769707 185336617 907543129 363472428 496721171 371455105 906628987 374434844
```

## Result

200,000 programs, 0 `invalid`, 0 `parse-error`:

| Binary | fn | error-unsound | tp | fp | tn | perpetual |
|---|---:|---:|---:|---:|---:|---:|
| **872b016** (`main`) | **12** | **1** | 65,883 | 67,997 | 60,736 | 5,371 |
| 1bb4def, same programs | 1,685 | 2,391 | 64,210 | 65,003 | 61,340 | 5,371 |

12 of the 200 seeds have a violation. 12 false negatives in 200,000 programs is
0.06 per 1,000 (8.4 per 1,000 for 1bb4def on the same programs). Going from
1bb4def to 872b016, 1,675 false negatives become true positives and 2 true
positives become false negatives (classes B′ and I below).

| Class | fn | error-unsound | Case | 1bb4def |
|---|---:|---:|---|---|
| B. A functional updater under an `if` in render: `if (!s) setS((p) => 0)` | 6 | | `guarded-updater-in-render` | fn too |
| B′. The same under `&&` or `?:`: `!s && setS((p) => 0)` | 1 | | `guarded-updater-in-render-expression` | **Warning** (lost by 05eaf7c, #332) |
| F. A child writing the parent's current value during render (React bails out) | | 1 | `cross-setter-same-value-in-child-render` | Error too |
| H. An effect dep joining a `useMemo` value with a fresh fallback: `m ?? { v: 0 }` | 4 | | `memo-value-nullish-fallback-effect-dep` | fn too |
| I. One module helper taking the setter, called twice in an effect | 1 | | `helper-setter-param-called-twice-in-effect` | **Warning** (lost by 6b31301, #332) |

The 22 programs of 2026-11-24, re-run on 872b016: classes A, C, E and G are
fixed (13 false negatives and 2 Errors); B (3 programs), D (1) and F (3) remain.

## Loop-claim precision

| | 872b016 | 1bb4def, same programs |
|---|---:|---:|
| Programs: tp / (tp + fp) | 49.2 % (65,883 / 133,880) | 49.7 % (64,210 / 129,213) |
| Programs whose strongest claim is a Warning: React loops | 43.7 % (51,828 / 118,563) | 42.8 % (47,381 / 110,660) |
| Error claims on a component React rendered: React loops | 99.9 % (14,145 / 14,161) | 87.8 % (17,741 / 20,201) |

Of the 16 Error claims on a rendered component in a program that settles, 15
are `cross-setter-in-render` where React warned `cross-render-update`
(allowed by P2), and 1 is the class-F program. 1,247 programs that settle carry
an Error only on a component React never rendered, which P2 does not judge.
Per rule and severity (one claim per diagnostic):

| Rule | Severity | loops, on the component | loops, elsewhere | settles | precision |
|---|---|---:|---:|---:|---:|
| `infinite-loop` | error | 9,276 | 571 | 796 | 87.2 % |
| `infinite-loop` | warning | 87,826 | 19,133 | 96,120 | 43.3 % |
| `setter-in-render` | error | 4,717 | 272 | 512 | 85.8 % |
| `setter-in-render` | warning | 13,199 | 2,066 | 10,894 | 50.5 % |
| `cross-component-infinite-loop` | warning | 4,225 | 1,103 | 5,380 | 39.5 % |
| `cross-setter-in-render` | error | 14 | 2 | 16 | 43.8 % |
| `cross-setter-in-render` | warning | 265 | 83 | 478 | 32.1 % |

The cases are in `oracle/cases/` with `known=fn` or `known=error-unsound`.
