# HTTP/1 fuzzing

The targets use public Rust APIs and separate four properties:

- `h11r_receive`: arbitrary peer bytes must not panic or loop without input.
- `h11r_fragmentation`: changing transport chunk boundaries, or receiving EOF
  before the first poll, must not change the accepted semantic message or
  error classification.
- `h11r_send`: valid request and response bytes emitted by one role must be
  accepted by the opposite role with the same body.
- `h11r_exchange`: across reused cycles, early responses, and complete sends,
  a server response head must announce `close` exactly when the connection
  will not persist.

Every target that polls also checks the receive contract: `keep_alive` never
becomes true again, `NeedResponse` is returned only while a response is
unfinished, and after a close, a protocol switch or an error no event follows
and no byte is accepted.

CI runs a deterministic pull-request-sized budget for every target, with a
fixed `-seed`, the checked-in seeds of `fuzz/seeds/<target>` and the token
dictionary `fuzz/h11r.dict`:

```console
make fuzz
```

New inputs go to the untracked `fuzz/corpus/<target>`. When the CI job fails,
it uploads `fuzz/artifacts` as the `fuzz-artifacts` artifact; reproduce a
crash with `cargo +nightly fuzz run <target> <artifact file>`.

Give a target a longer time budget when changing protocol parsing:

```console
cargo +nightly fuzz run h11r_fragmentation fuzz/corpus/h11r_fragmentation \
  fuzz/seeds/h11r_fragmentation -- -dict=fuzz/h11r.dict -max_total_time=600
```

A seed file is the exact input of its target: a control byte, then wire bytes
(`h11r_receive`, `h11r_fragmentation`); a control byte, eight choice bytes and
wire bytes (`h11r_exchange`); a control byte, a value length and the value
followed by the body (`h11r_send`). Add a seed for each new protocol feature.

One-byte inputs expand to protocol-shaped request or response seeds; longer
inputs are interpreted as raw peer bytes. Convert a confirmed minimized crash
into the smallest deterministic regression test.
