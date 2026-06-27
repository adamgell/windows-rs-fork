# Win32 metadata snapshot

This directory holds the **canonical RDL snapshot** of the Win32 API surface that
`windows-rdl` scrapes from the Windows SDK headers. Each `.rdl` file is one Win32
namespace, written in the human-readable [RDL](../../crates/libs/rdl/readme.md)
text format.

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
the seed (`crates/tools/win32/src/foundation_seed.rdl`), or the scraper, and commit
the resulting diff. Hand edits will be overwritten on the next run.

See [`docs/crates/windows-rdl.md`](../../docs/crates/windows-rdl.md) for the design
and roadmap of the in-house metadata pipeline that replaces the external
`win32metadata` project.
