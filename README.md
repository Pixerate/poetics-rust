# poetics-rust

The Rust adapter for [Poetics](https://github.com/Pixerate/poetics), which
records why each unit of code exists and changed. This program reads Rust files
and reports their units: functions, methods, types and traits, with their hashes
and the links between them.

You don't run it yourself. Poetics runs it, as described in
[Adapters for other languages](https://github.com/Pixerate/poetics/blob/main/docs/getting-started.md#adapters-for-other-languages).

## Install

```bash
npm install --save-optional @poetics/adapter-rust
```

It holds ready-built programs for macOS and Linux. Name it in your repository's
`.poetics/config.json`:

```json
{
  "version": 1,
  "adapters": [
    { "name": "rust", "command": ["poetics-rust"], "include": ["**/*.rs"] }
  ],
  "include": ["src/**/*.rs"]
}
```

### Build it yourself

With Rust 1.88 or later, run:

```bash
cargo build --release
```

Then put `target/release/poetics-rust` on your `PATH`.

## What it reads

- **Units** are the functions, methods, structs, enums, unions, traits and type
  aliases, private ones too. Test code is left out, and code declared inside a
  function is part of that function.
- **Names** are Rust's own: `Canvas::draw`, and `<Canvas as From<Size>>::from`
  for a trait's method.
- **`#[cfg]` branches** that declare the same thing are one unit.
- **Links** come from the source alone, following modules, `use` and the types it
  states. One is reported only when one unit can be meant; anything else is listed
  as unresolved, with the reason.
- **Tests** are not units, but Poetics can ask what they use, to link each unit to the
  tests that cover it. That includes tests in the same file as the code.
- **Macros** are not expanded. Items written inside one such as `pin_project!`
  are read, and so are the arguments of ones like `format!`. Items that a macro
  makes are not seen.

## Licence

MIT
