# Highline

Spiritual successor to Mainline DHT: a server-capable, QUIC/0-RTT DHT with a
public routing table and a permissioned (WoT) routing table.

## Verifying noq 0-RTT

`examples/noq_0rtt.rs` checks 0-RTT directly on top of `noq` (without iroh).
Generated data is stored in `examples/data/` (gitignored), independent of the
directory you run the commands from.

```sh
# Terminal 1
cargo run --release --example noq_0rtt -- server --listen 127.0.0.1:4433

# Terminal 2
cargo run --release --example noq_0rtt -- client \
  --addr 127.0.0.1:4433 \
  --rounds 10
```

By default the server writes its self-signed certificate to
`examples/data/noq-0rtt-cert.der` and the client trusts that same path. Use
`--cert-out <path>` / `--ca <path>` to override. `--insecure` on the client
skips certificate verification (testing only). Use `--disable-0rtt` on the
server to confirm fallback to full handshakes.

The server prints `is_0rtt=true` for streams whose data arrived in the client's
first flight; the client prints `accepted 0-RTT` when the server accepted the
early data.

The example keeps each connection open briefly after the echo so fresh TLS
session tickets arrive before closing; TLS 1.3 0-RTT tickets are single-use, so
closing too early causes later rounds to fall back to a full handshake.
