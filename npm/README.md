# @poetics/adapter-rust

The Rust adapter for [Poetics](https://github.com/Pixerate/poetics), which
records why each unit of code exists and changed. It holds ready-built
programs, so you don't need to compile anything to use it.

```bash
npm install --save-optional @poetics/adapter-rust
```

Then name it in `.poetics/config.json`:

```json
{
  "adapters": [
    { "name": "rust", "command": ["poetics-rust"], "include": ["**/*.rs"] }
  ],
  "include": ["src/**/*.rs"]
}
```

It runs on macOS 11 or later (Apple silicon and Intel) and on any Linux (x64 and
arm64), Alpine included. Windows is not supported.
