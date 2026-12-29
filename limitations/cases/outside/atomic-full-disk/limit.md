# `writeAtomic` keeps the old file when the new one does not fit (holds)

- **Property:** `writeAtomic fails  =>  file == old  and  no temporary file stays`.
- **0.9.2:** true, with a limit of 50 KB for a file of 400 KB. Rust does the same by hand; C needs the same steps.
- **To keep in mind:** `writeText`, `append` and `copy` do give an error, but `writeText` and `copy` had already emptied the old file, and `append` leaves a part. That is the usual meaning of these functions; the page only says it of `writeAtomic` by contrast.
- **Not known:** the promise "even if the power goes" was read in the code (`F_FULLFSYNC`, then `rename`, then the folder) and not tried.
