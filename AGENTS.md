# AGENTS.md

The Rust adapter for [Poetics](https://github.com/Pixerate/poetics). The contract
is that repository's ADR 0025 and `schemas/adapter-*.schema.json`; what a unit is
in Rust is ADR 0055, and how tests are linked is ADR 0058. Change those first if the behaviour should differ.

## Commands

```bash
cargo test
cargo clippy --all-targets -- -D warnings
cargo build --release
node --test npm/test/*.test.js   # the npm package's launcher
```

Releases are described in [`RELEASING.md`](RELEASING.md).

The identity gate checks that records survive renames, moves, splits and merges
in real projects. Run it in a Poetics checkout with this build on your `PATH`,
after any change to units, hashes or fingerprints:

```bash
pnpm gate --fetch --only ripgrep
pnpm gate --only axum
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
| `tests.rs` | What each file's test code uses |
| `lib.rs` | A batch from request to response |

`npm/` is the npm package: a launcher that runs the program built for the machine.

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
