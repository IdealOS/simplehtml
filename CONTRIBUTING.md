# Contributing to simplehtml

simplehtml renders content nobody vouches for, such as email, so its first
rule is that no input may crash it, hang it or make it use unbounded memory.
After that come correctness and speed. New features come only after both.

## Rules for every pull request

- **A feature:**
  - adds corpus cases (`simplehtml/tests/corpus/`);
  - adds Chromium references, flipping `fail` to `pass` where it now
    matches (`simplehtml/tests/compat/`, `simplehtml/tests/wpt/`);
  - adds a fuzzer grammar rule (`simplehtml/fuzz/`);
  - updates its row in [docs/compatibility.md](docs/compatibility.md);
  - checks that trees in the stored format still read (`Doc::VERSION`).
- **A performance change** keeps the layout dumps and pixel snapshots
  identical. It shows its work counters and instruction counts before and
  after, as the `bench` job reports them.
- **Any rise in work counters or instruction counts** is explained in the
  pull request. The bench job fails a pull request when any count is more
  than 3% above its base's.
- **Any rise in memory** is explained in the pull request, too, and kept as
  small as it can be. `simplehtml/tests/memory.txt` has what each corpus page
  takes; `cargo test` fails when a page takes 2% more than its line there.
- **A bug fix** adds a regression test. A crash the fuzzer found goes in
  `simplehtml/tests/regressions/` (see `simplehtml/fuzz/regress.sh`).

## The corpus

Every corpus page is open-licensed or public. Its source and licence are in
its directory's `SOURCES.tsv`. Add a page with:

```sh
node tools/html-corpus-import.ts EMBEDDER NAME FILE --source TEXT --license SPDX
```

Real email must be anonymized first, keeping its shape, with
`tools/anonymize-email`.

## Checks to run

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

`UPDATE_SNAPSHOTS=1` and `UPDATE_GOLDEN=1` rewrite the painter's pictures,
and `UPDATE_DUMPS=1` rewrites the layout dumps. Only rewrite them for a change
you mean, and say so in the pull request.
