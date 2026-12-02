---
title: Protocol handoff
description: Accept an HTTP/1.1 Upgrade to WebSocket and hand the connection, with the bytes that already arrived, to wsproto.
---

# Protocol handoff

After a successful Upgrade or CONNECT, HTTP/1.1 ends at an exact byte on the
connection, and everything after it belongs to another protocol. h11r stops
at that byte and gives you what it has already received beyond it. This page
upgrades a connection to WebSocket and hands it to
[wsproto](https://python-hyper.org/projects/wsproto/).

## Install wsproto

The example uses wsproto for the WebSocket side:

=== "uv"

    ```console
    uv add wsproto
    ```

=== "pip"

    ```console
    python -m pip install wsproto
    ```

## Run the upgrade

Save this program as `websocket_upgrade.py`:

```python title="websocket_upgrade.py"
--8<-- "examples/python/websocket_upgrade.py"
```

Run it:

```console
python websocket_upgrade.py
```

It prints:

```text
server accepted Upgrade request for /chat
client received WebSocket text: 'welcome'
```

The program checks the WebSocket fields that the handshake requires
([RFC 6455 §4.2.1](https://www.rfc-editor.org/rfc/rfc6455#section-4.2.1)).
A production server also applies its own origin and authentication policy.

## Stop at the request

```python
--8<-- "examples/python/websocket_upgrade.py:boundary"
```

The request offers a switch with `Connection: Upgrade` and an `Upgrade` field
([RFC 9110 §7.8](https://www.rfc-editor.org/rfc/rfc9110#section-7.8)). After
its `EndOfMessage`, the server's `next_event()` returns `NEED_RESPONSE`:
until the server answers, h11r cannot know whether the next bytes are HTTP.

## Accept the switch

```python
--8<-- "examples/python/websocket_upgrade.py:switch"
```

A `101 Switching Protocols` response accepts the switch
([RFC 9110 §15.2.2](https://www.rfc-editor.org/rfc/rfc9110#section-15.2.2)).
HTTP on this connection ends with the empty line that ends its head. To
refuse, send a final response instead, and the connection stays HTTP.

The server's next `next_event()` returns `ProtocolSwitched`, its last event.
Its `trailing_data` holds what the client sent after the request, here
nothing yet.

## Hand the bytes on

```python
--8<-- "examples/python/websocket_upgrade.py:handoff"
```

The client receives the `101` as an `InformationalResponse`, and then
`ProtocolSwitched`. The first WebSocket frame arrived in the same read as the
`101` response: `ProtocolSwitched.trailing_data` holds those bytes, and `eof`
says whether the transport already reached end of file. Pass them to the next
protocol before reading the transport again. From here on, every byte goes to
wsproto, not to h11r: after `ProtocolSwitched`, `next_event()` and
`receive_data()` raise `LocalProtocolError`.

A successful CONNECT works the same way: after a `2xx` response, the
connection is a tunnel
([RFC 9110 §9.3.6](https://www.rfc-editor.org/rfc/rfc9110#section-9.3.6)).
The client receives `Response` and then `ProtocolSwitched`, whose
`trailing_data` holds the first tunnelled bytes. No `EndOfMessage` comes
between them, on either side, because the tunnel takes the place of the
response body.

A request with a body switches where the request ends. A server that sends
`101` before it has read the body still receives the rest as `Data`, then
`EndOfMessage`, and only then `ProtocolSwitched`.

## Next steps

- The [events reference](../reference/events.md) for `ProtocolSwitched`.
- [Handle events](../guides/events.md) for where `NEED_RESPONSE` appears.
