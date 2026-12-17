# When a version is released

A version without a suffix, such as 0.9.0, is released only when all of this is true. **One known critical defect stops it, whatever else is finished.**

| | What has to be true | Where it is seen |
|---|---|---|
| 1 | No known defect of ownership or memory: use after free, double free, race, or a leak that grows | `docs/VALIDATION.md` |
| 2 | No program known to give a wrong result, or a different one in memory (`fogu run`) and as an executable | `docs/VALIDATION.md` |
| 3 | The tests of the runtime and of several cores pass, repeated, with 1 to 16 cores | `docs/VALIDATION.md` |
| 4 | Each module of the standard library says what it does, what it lacks and how stable it is | `docs/STDLIB.md` |
| 5 | The whole CI passes on every supported system | the `build` workflow |
| 6 | The benchmarks and the sizes of the executables can be repeated with a script | `docs/VALIDATION.md` |
| 7 | The known limits are published, with how serious each is | `docs/VALIDATION.md`, the site |

While one is missing, nothing new is added beyond what the version already has begun.

## Who says that it is true

Not only who wrote the code or the tests. A result counts when it can be repeated: it has the command, the version of the compiler (commit), the system, the processor, the configuration and what came out. The CI runs what it can on machines that nobody prepared by hand.

A failure of the program, a timeout and a machine without resources are three different results, and are written down as such: a slow test on a busy machine says nothing about the program, and a timeout is not a pass.

## Betas

A version with a suffix, such as 0.9.0-beta.1, is for trying. It may have limits and experimental parts, and its notes say which. It may not have a **known critical defect**: points 1 and 2 hold for it as they do for a final version, and so does point 5. It is a pre-release on GitHub, and is not for programs that matter.

## Defects stay in the record

`docs/VALIDATION.md` lists the defects that were found and corrected, not only the tests that pass: the smallest program, the cause, the commit that corrects it and the test that keeps it from coming back.
