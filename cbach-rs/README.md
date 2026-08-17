# cbach-rs

The **Rust client library** for Continuum Bach. A program uses it to build an
agent, connect to a service, send the agent, and decode the result.

## Responsibilities

- Connect to a `cbach-service` and run agents against it.
- Offer ergonomic ways to *build* agents.
- Map failures into a rich client error type.

## Features

- `Client` / `ClientConfig` — connect and `run(agent)`.
- `Connection` — one link; implements `cbach_core::Coordination`, so
  `tell`/`ask`/`nask`/`get` work directly.
- `Transport` (+ `TcpTransport`) — the swappable, mockable byte round-trip.
- `builder` — term constructors `atom`/`compound` and field constructors
  `field`/`var`, primitives `tell/ask/nask/get(impl Into<Term>)`, `seq/par/choice`,
  and the fluent `AgentExt`.
- `bach!` — re-exported compile-time DSL (from
  [`cbach-rs-macros`](../cbach-rs-macros/README.md)).
- `blocking::BlockingClient` — a synchronous wrapper (default `blocking` feature).
- `lang` feature — `parse`/`run_str` for cBach source strings.

## Usage

```rust
use cbach_rs::{Client, bach};

# async fn demo() -> Result<(), cbach_rs::ClientError> {
let client = Client::default();                       // 127.0.0.1:2138
let resolving = client.run(bach!(tell(a) ; ask(a))).await?;
println!("{resolving:?}");
# Ok(()) }
```

Build agents three equivalent ways — `bach!` (compile-time), the `builder`
functions, or `lang::parse` (runtime strings) — all yield a `cbach_core::Agent`.

## Implementation choices

- **Async core with a thin blocking wrapper.** `BlockingClient` owns a runtime and
  `block_on`s the async API (handy for the CLI).
- **Server-side evaluation, thin client.** The client never decomposes agents or
  runs operators — it sends a whole `Agent` and decodes one `AgentResolving`. One
  connection per agent suffices.
- **`Transport` trait** keeps TCP swappable and makes `Connection` testable with a
  mock; the `Coordination` impl uses interior mutability (`Mutex`) so primitive
  sugar is available behind `&self`.

## Protocol

Every message is **length-framed** (`u32` prefix), and a reply is an **envelope**:
the bindings, a `CoordinationError`, or a report that the request was undecodable.
A server-side failure therefore surfaces as `ClientError::Coordination` with its
cause intact, and the connection stays usable. See
[`../docs/wire-protocol.md`](../docs/wire-protocol.md).

Remaining follow-up: one round-trip in flight per connection (no pipelining).

## More

- [`docs/architecture.md`](docs/architecture.md),
  [`docs/diagrams/arch.puml`](docs/diagrams/arch.puml),
  [`docs/diagrams/interaction.puml`](docs/diagrams/interaction.puml).
