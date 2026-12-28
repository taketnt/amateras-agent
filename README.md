# Amateras Agent

An independent Rust implementation of selected [Hermes Agent](https://github.com/NousResearch/hermes-agent) behavior. Early development. No affiliation with Nous Research.

The CLI runs a single turn over JSON Lines. It has no network transport, shell execution, telemetry, automatic provider selection or Nous service integrations. A caller supplies model responses. State is in memory.

## Try it

Tested with Rust 1.85.0. Cargo may download build dependencies on the first run.

```sh
cargo run --locked -- profile 'agent:main~:dm'
cargo run --locked -- chat Review < examples/replies.jsonl
cargo test --locked
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
```

Each request on stdout contains messages and the todo_list tool schema. Send one assistant message or Chat Completions response per line on stdin. Tool arguments are JSON strings. The last line contains the answer. The example replays two fixed responses and ends with `{"answer":"Review started."}`. A live model is not bundled. Limits per turn are 12 model steps, 32 calls per step and 1 MiB per input line.

[Source mapping and upstream review](docs/UPSTREAM.md) · [Porting plan](docs/PORTING.md) · [License review](docs/LICENSE-REVIEW.md) · [MIT](LICENSE) · [Upstream notices](notices/Hermes-Agent.txt)
