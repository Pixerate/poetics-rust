# AGENTS.md

The Rust adapter for [Poetics](https://github.com/Pixerate/poetics). The contract
is that repository's ADR 0025 and `schemas/adapter-*.schema.json`; what a unit is
in Rust is ADR 0055. Change those first if the behaviour should differ.

## Commands

```bash
cargo test
cargo clippy --all-targets -- -D warnings
cargo build --release
```

## Where things are

| File | Holds |
| --- | --- |
| `protocol.rs` | The request and response |
| `source.rs` | One parsed file, and what its attributes say |
| `declarations.rs` | Finding declarations in one file |
| `tree.rs` | Normalised code, hashes and fingerprints |
| `interface.rs` | What callers depend on |
| `index.rs` | The batch's crates, modules and names, for resolving uses |
| `uses.rs` | Links from one unit to others |
| `lib.rs` | A batch from request to response |

## Rules

- Every change ships with tests. A bug fix has one that fails without it.
- **Hashes are stored in people's repositories.** A change that alters them for
  unchanged code raises `RULES`; `hashes_stay_the_same_between_versions` fails to
  remind you. Hashes are taken over tokens, not `syn`'s tree, so that a new `syn`
  cannot change them.
- What the units of a file are, and their content hashes, depend on that file
  alone: Poetics also reads files alone, as they were at a commit. The interface
  hash may depend on the whole batch.
- Never guess a link. If more than one unit could be meant, report it as unresolved.
- Commits follow [Conventional Commits](https://www.conventionalcommits.org/).
