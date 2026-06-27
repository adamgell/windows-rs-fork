# Win32 metadata snapshot

This directory holds the **canonical RDL snapshot** of the Win32 API surface that
`windows-rdl` scrapes from the Windows SDK headers. Each `.rdl` file is one
**defining-header partition** — e.g. `wingdi.rdl` is `Windows.Win32.Wingdi`, holding
exactly the declarations `wingdi.h` defines — written in the human-readable
[RDL](../../crates/libs/rdl/readme.md) text format. The partitioning follows the
source (the clang cursor's defining header), not an editorial namespace taxonomy.

The merged binary `Windows.Win32.winmd` that downstream tooling consumes is *not*
checked in (winmd is a binary format, and `*.winmd` is git-ignored). This text
snapshot is committed instead so the API surface can be browsed directly and so
changes show up as readable diffs in pull requests — the same reason the generated
`windows` and `windows-sys` crates are committed.

## Generated — do not edit by hand

These files are produced by `tool_win32`:

```sh
cargo run -p tool_win32
```

Re-run the tool after changing the manifest (`crates/tools/win32/src/win32.toml`),
the hand-authored vocabulary seed (`metadata/win32/metadata.rdl`), or the scraper,
and commit the resulting diff. Hand edits will be overwritten on the next run — the
tool clears the generated partitions (preserving only the seed) and re-emits the
whole closure.

See [`docs/crates/windows-rdl.md`](../../docs/crates/windows-rdl.md) for the design
and roadmap of the in-house metadata pipeline that replaces the external
`win32metadata` project.
