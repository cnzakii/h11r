# h11r

A Sans-I/O HTTP/1.1 protocol engine. `h11r` turns HTTP messages into wire
bytes and peer bytes into events, enforcing message framing and connection
state. It never touches a socket: your code owns the transport, runtime,
timeouts, and application policy.

This crate is the Rust core of the [`h11r` Python package][python-docs]. It
supports client and server roles, HTTP/1.0 peers, `Content-Length` and chunked
framing, keep-alive, informational responses, trailers, pipelining, and
protocol handoff after Upgrade or CONNECT.

> `h11r` is alpha software. Its public API may change.

## Example

One `Connection` represents one endpoint. Send methods return bytes for your
transport to write; bytes your transport reads go to `receive_data`, and
`next_event` turns them into events.

```rust
use h11r::{
    Connection, Event, Headers, Method, NextEvent, Request, Response, Role, State, StatusCode,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut client = Connection::new(Role::Client);
    let mut server = Connection::new(Role::Server);

    // The client serializes a request head and its (empty) body.
    let mut wire = client.send_request(Request::new(
        Method::GET,
        "/hello",
        Headers::from([("Host", "example.test")]),
    ))?;
    wire.extend(client.end_of_message(Headers::new())?);

    // The server parses the bytes its transport read.
    server.receive_data(&wire)?;
    let NextEvent::Event(Event::Request(request)) = server.next_event()? else {
        panic!("expected a request head");
    };
    assert_eq!(request.target, b"/hello");
    // The body length is known before the body is read.
    assert_eq!(request.content_length(), Some(0));
    assert!(matches!(
        server.next_event()?,
        NextEvent::Event(Event::EndOfMessage(_))
    ));

    // A response is a head, its body, and the end of the message.
    // Without a reason of its own, the head carries the standard `OK`.
    let mut wire = server.send_response(Response::new(
        StatusCode::OK,
        Headers::from([("Content-Type", "text/plain"), ("Content-Length", "5")]),
    ))?;
    wire.extend(server.send_data(b"hello")?);
    wire.extend(server.end_of_message(Headers::new())?);

    // A body can arrive as any number of `Data` events.
    client.receive_data(&wire)?;
    let mut body = Vec::new();
    loop {
        match client.next_event()? {
            NextEvent::Event(Event::Response(response)) => {
                assert_eq!(response.status.as_u16(), 200);
            }
            NextEvent::Event(Event::Data(data)) => body.extend_from_slice(data.data),
            NextEvent::Event(Event::EndOfMessage(_)) => break,
            other => panic!("unexpected {other:?}"),
        }
    }
    assert_eq!(body, b"hello");

    // Both messages are complete and the connection persists, so each
    // endpoint has already started its next cycle.
    assert!(client.keep_alive() && server.keep_alive());
    assert_eq!(client.local_state(), State::Idle);
    assert_eq!(server.next_event()?, NextEvent::NeedData);
    Ok(())
}
```

## Driving a connection

- `next_event` returns `NextEvent::NeedData` when the next event needs more
  bytes: read from the transport, then call `receive_data`. Pass an empty slice
  at transport EOF so a clean close is distinguished from a truncated message.
- `NextEvent::NeedResponse` means a server has read the whole request and
  still owes its response: finish sending it, without reading the transport.
  A pipelined request waits behind it, or the request proposed an Upgrade or
  CONNECT switch for the response to accept or decline.
- Each event is delivered once. `Event::ProtocolSwitched` ends HTTP after a
  `101` or a successful CONNECT and hands over the bytes that belong to the
  next protocol; `Event::ConnectionClosed` reports a clean EOF. After either,
  or after an error from `next_event`, `next_event` and `receive_data` return
  `LocalProtocolError`.
- A completed exchange needs no reset: once both messages have ended and
  `keep_alive` is `true`, the connection is ready for the next one.
- Write every byte returned by a send method, in order, before the next send.
  Follow a head with any number of `send_data` calls and `end_of_message`.
  `send_data_framing` sends body bytes without copying them: write its
  `prefix`, the body, then its `suffix`.
- `Headers` keeps fields in order with their original casing; build it from
  pairs such as `Headers::from([("Host", "example.test")])`.
- `RemoteProtocolError` reports invalid peer input, classified by `kind()`.
  A server can answer with `suggested_status_code` and then close; a client
  can retry an idempotent request on a new connection after
  `ErrorKind::NoResponse`, when the server closed before answering.
  `LocalProtocolError` reports an operation the current state or framing does
  not allow. `next_event` returns either as a `ProtocolError`.
- When `keep_alive` is `false`, close the transport after the exchange.

`Limits` bound each inbound head or trailer section; set them with
`Connection::new(role).limits(Limits::default().with_max_header_count(50)?)`.
Body size, timeouts, and read back-pressure remain the caller's policy.

The [documentation site][python-docs] explains the protocol model in depth; its
examples use the Python API, which mirrors these Rust types.

[python-docs]: https://h11r.readthedocs.io/
