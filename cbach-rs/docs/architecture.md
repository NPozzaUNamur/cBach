# cBach-rs — architecture

`cbach-rs` is a Rust **client library** for the cBach coordination model. It lets
a program build an agent, connect to a cBach service, send the agent, and decode
the result.

> **Design update (2026-06-24).** This supersedes the earlier draft. The service
> now evaluates a **whole agent server-side** (`Agent` in → `AgentResolving` out),
> and `Agent`/`AgentResolving` live in `cbach-core`. So the client no longer
> decomposes agents, runs operators, or opens a connection per `||`/`+` branch —
> there is **no client-side `Runner`**, and **no separate client `Agent` AST**.
> The client builds a `cbach_core::Agent`, sends it on one connection, and decodes
> the `AgentResolving`.

The structural view is `docs/diagrams/arch.puml`; the runtime view is
`docs/diagrams/interaction.puml`.

## Goals → where they live

| Goal | Realised by |
|---|---|
| Connect to a service | `Client` + `Connection` + `transport` |
| Send an agent, get its result | `Connection::run(Agent) -> AgentResolving` |
| Perform primitives (tell/ask/nask/get) | `Connection` implements `cbach_core::Coordination` |
| Build agents programmatically | `builder` free functions + `AgentExt` fluent trait |
| Build agents from cBach syntax | the `bach!` macro (`cbach-rs-macros`) |
| Build agents from source strings | `lang` feature (`run_str`) |
| Synchronous use | `blocking::BlockingClient` |

## Module map

```
cbach-rs/ (library)
  lib.rs         crate docs + re-exports (incl. `bach!`)
  error.rs       ClientError
  transport.rs   Transport trait + TcpTransport
  connection.rs  Connection (owns a Transport; run; impl Coordination)
  client.rs      Client, ClientConfig
  builder.rs     tell/ask/nask/get, seq/par/choice, AgentExt
  blocking.rs    (feature "blocking") BlockingClient
  lang.rs        (feature "lang")     parse + Client::run_str
cbach-rs-macros/ (proc-macro crate)   bach! { … }
```

- **`Client` / `ClientConfig`** — the entry point. Holds the service `SocketAddr`;
  `connect()` opens a `Connection`, `run(agent)` is a one-shot convenience
  (connect + run). One connection per agent is enough because evaluation is
  server-side.
- **`Connection`** — one live link. `run(agent)` does a single request/response
  round-trip via its `Transport`, returning the agent's `AgentResolving` (its
  variable bindings). The transport sits behind a `Mutex`, which serialises
  in-flight requests to match the one-at-a-time wire protocol.
- **`transport::Transport`** (`#[automock]`) + **`TcpTransport`** — the byte
  round-trip: `request(Agent) -> Result<AgentResolving, ClientError>`. `TcpTransport`
  runs it over a `tokio` TCP stream using `cbach_core::protocol`. The trait keeps
  the medium swappable and makes `Connection` testable without sockets.
- **`builder`** — `tell/ask/nask/get` free functions returning `cbach_core::Agent`,
  the `seq/par/choice` combinators, and the fluent `AgentExt` trait
  (`tell("x").seq(ask("y"))`).
- **`bach!`** (in `cbach-rs-macros`) — a compile-time DSL parsing cBach surface
  syntax into `builder` calls, with cBach precedence (`+` < `||` < `;`) and
  right-associativity matching `cbach-language`. Re-exported from `cbach-rs`.
- **`blocking::BlockingClient`** — a synchronous wrapper owning a `tokio` runtime
  (`block_on`); for the CLI / non-async callers.
- **`lang`** (feature) — `parse(&str) -> Agent` and `Client::run_str`. Trivial now
  that `cbach-language` parses directly into `cbach_core::Agent` (no conversion).
- **`error::ClientError`** — `Connect | Transport | Protocol | Coordination`,
  `Display + Error`, with `From<CoordinationError>`.

## Error handling & protocol limitations

The inherent API returns the rich `ClientError`; the `Coordination` impl maps
client failures into `CoordinationError::UnspecifiedError`.

Both former protocol limitations are **closed** (step 6, Phase A):

1. **Length framing.** Every message carries a `u32` length prefix; the transport
   keeps a `BytesMut` across reads, so a reply spanning several TCP segments is
   reassembled and two replies arriving together are split.
2. **Error channel.** The reply is an envelope — `Resolved` / `Failed` /
   `Malformed`. A coordination failure surfaces as `ClientError::Coordination`
   carrying the original `CoordinationError`, an undecodable request as
   `ClientError::Protocol`, and the connection survives both.

See [`../../docs/wire-protocol.md`](../../docs/wire-protocol.md).

Because evaluation (including choice commit/cancellation) is now entirely
server-side, the earlier draft's "choice side-effect leak" caveat no longer
concerns the client.

## Testability

- `Transport` is an `#[automock]` trait, so `Connection` is unit-tested with a
  `MockTransport` (no sockets). `Client`/`TcpTransport`/`BlockingClient`/`run_str`
  and the `bach!` macro are covered by `tests/roundtrip.rs` against a real
  `cbach-service`. Per the standing rule, every change ships with tests and a
  `cargo tarpaulin` pass (all `cbach-rs/src` files at 100%; the proc-macro crate
  runs at compile time and is exercised — though not line-counted — via the
  macro round-trip tests).

## Feature flags

- `blocking` (default) — the synchronous wrapper.
- `lang` (default) — pulls in `cbach-language`; enables `parse` / `run_str`.

## Open items (not in this milestone)

- Connection pooling for concurrent agents (one connection is one-in-flight).
- Request pipelining (the service already serves several frames per read).
- Reconnection / backoff policy.
