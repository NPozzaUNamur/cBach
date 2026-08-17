# cbach-bridge

Inter-service distributivity, built **over** cBach rather than inside it. The
bridge is an ordinary cBach *client of two services* — a local one and its
parent — that carries selected terms from the local **outbox** blackboard up to
the parent. Neither service is modified, and neither knows it exists.

## Responsibilities

- Drain a local blackboard of the `(functor, arity)` signatures it is configured
  to forward.
- Push each term to the parent service, then consume it locally.
- Survive an unreachable service on either side, without blocking any producer.

## Features

- `Signature` — a `(functor, arity)` pair; builds the `ask` template and rebuilds
  the ground term from the bindings it returns.
- `Link` / `ReconnectingLink` — one agent round-trip with a service; connects
  lazily and re-opens after a byte-level failure.
- `Forwarder` — the four-step loop for one signature.
- `Backoff` — exponential retry with equal jitter.
- `Bridge` — one forwarder per signature, each in its own task.
- `BridgeError` — configuration and forwarder failures.

## The loop

For each configured signature `f/n`:

1. `ask(f(?a₀,…,?aₙ₋₁))@outbox` on the **local** service — suspends server-side,
   so an idle forwarder sends no traffic at all;
2. rebuild `f(v₀,…,vₙ₋₁)` from the bindings;
3. `tell(f(v₀,…,vₙ₋₁))@target` on the **parent** service;
4. `get(f(v₀,…,vₙ₋₁))@outbox` on the local service.

Reading before consuming makes delivery **at-least-once**: a crash between steps 3
and 4 re-forwards on restart, rather than losing the term. Duplicates are
therefore possible, and forwarded terms should carry a window or sequence field.

## Usage

```sh
CBACH_BRIDGE_PARENT=10.0.0.1:2138 \
CBACH_BRIDGE_FORWARD=mean/2,alarm/1 \
CBACH_BRIDGE_OUTBOX=outbox \
CBACH_BRIDGE_TARGET=ward \
cargo run -p cbach-bridge
```

| Variable | Required | Meaning |
|---|---|---|
| `CBACH_BRIDGE_LOCAL` | no | Local service address (default `127.0.0.1:2138`) |
| `CBACH_BRIDGE_PARENT` | **yes** | Parent service address |
| `CBACH_BRIDGE_FORWARD` | **yes** | Signatures, e.g. `mean/3,alarm/1` |
| `CBACH_BRIDGE_OUTBOX` | no | Local blackboard to drain (default: the service's default) |
| `CBACH_BRIDGE_TARGET` | no | Parent blackboard to write to (default: the parent's default) |
| `CBACH_BRIDGE_LIFETIME` | no | Lifetime in ms attached to each forwarded `tell` |

An unconfigured process exits with status 2: without a parent and a forward list
the bridge would carry nothing, which is an error rather than a no-op.

## Implementation choices

- **A client, not a component.** The bridge uses only `tell`/`ask`/`get`, so
  distribution needs no addition to the language, the protocol or the service.
- **Signatures, not wildcards.** Terms are flat, so a `(functor, arity)` pair is
  all the shape information a forwarder needs — and it makes "nothing but the
  configured signatures leaves the node" true by construction.
- **A link pair per forwarder.** A connection carries one request at a time and a
  forwarder is nearly always parked in `ask`; sharing a link would let a quiet
  signature block a busy one.
- **Transient versus semantic failures.** Only connect/transport failures are
  retried. A coordination or protocol failure abandons the iteration, so a term
  the parent always rejects cannot stall a signature forever.

## Known limitations

- **No location transparency.** A producer writes `tell(t)@outbox` and knows
  something else carries it; `@bbid` does not hide the remote. Restoring that is
  the `VirtualBlackboard` increment, for which the `TaskHandler` seam already
  exists.
- **At-least-once, so duplicates are visible.** Deliberate, against silent loss.
- **One parent, upward only.** No multiple parents, no downward reach, no
  blackboard-id resolution, no access control on the link.
- **Outbox growth** while the parent is unreachable is bounded only by the
  producer's `tell{d}` lifetimes.

## More

- [`../docs/distribution.md`](../docs/distribution.md) — the design and its rationale.
- [`../docs/wire-protocol.md`](../docs/wire-protocol.md) — the framing and reply
  envelope the bridge depends on.
- [`docs/diagrams/arch.puml`](docs/diagrams/arch.puml) — the crate's structure.
- [`docs/diagrams/interaction.puml`](docs/diagrams/interaction.puml) — the
  forwarding loop, including every failure branch.
- `tests/two_services.rs` — a child service, a parent service and a bridge,
  end-to-end over real sockets.
