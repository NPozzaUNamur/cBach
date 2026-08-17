# cbach-client-kit

The shared runtime of cBach's **long-running coordination clients**.

`cbach-rs` gives a program one round trip with a service. A client that must stay
up for days on an edge node needs two things more: a connection that re-opens
itself after the network drops, and a retry schedule that does not stampede when a
service comes back. Both live here.

This crate is why *"cBach is extended through clients"* is an architectural claim
rather than a coincidence. `cbach-bridge` (inter-service distributivity) and
`cbach-aggregator` (aggregate-and-flush) are peers over it, and neither required a
change to the service, the protocol or the model.

## Features

- `Link` — one agent round trip, as a trait, so a client's logic is unit-testable
  without a socket. Not dyn-safe (it returns `impl Future`), so consumers are
  generic over `L: Link`.
- `ReconnectingLink` — connects lazily; drops a connection that failed at the byte
  level so the next call opens a fresh one. Keeps the connection when the failure
  was the service's *answer*.
- `is_transient` — the line between a failure of the link (retry) and an answer
  from the service (do not).
- `attempt` / `attempt_until` — run an agent until the link cooperates, optionally
  giving up at a deadline.
- `Backoff` — exponential with **equal jitter**: the fixed half stops the retry
  loop spinning, the random half stops a floor's worth of gateways reconnecting in
  lockstep.

## Cargo features

| Feature | Gives a dependent |
|---|---|
| `mock` | `link::MockLink`, for its own unit tests |
| `test-support` | `testing::{reserve_port, start_service_on, start_service}` |

`reserve_port` and `start_service_on` are separate on purpose: holding an address
whose service does not exist *yet* is how a test drives a client's reconnection
path.

## One request at a time

A link holds its connection behind a mutex, so **a client that must keep two
primitives parked at once needs one link each**. Relatedly, never drop a call to
`Link::run` mid-flight: the request has been written, and abandoning it leaves the
reply on the socket for the next call to misread. Give each parked primitive its
own task rather than cancelling one in a `select!`.

Both consumers follow that rule, and it is the single most important thing to know
before writing a third.
