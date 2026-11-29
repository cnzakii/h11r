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
its `EndOfMessage`, the server's `next_event()` returns `PAUSED`: until the
server answers, h11r cannot know whether the next bytes are HTTP.

## Accept the switch

```python
--8<-- "examples/python/websocket_upgrade.py:switch"
```

A `101 Switching Protocols` response accepts the switch
([RFC 9110 §15.2.2](https://www.rfc-editor.org/rfc/rfc9110#section-15.2.2)).
HTTP on this connection ends with the empty line that ends its head. To
refuse, send a final response instead, and the connection stays HTTP.

## Hand the bytes on

```python
--8<-- "examples/python/websocket_upgrade.py:handoff"
```

The first WebSocket frame arrived in the same read as the `101` response.
`trailing_data` returns those bytes, and whether the transport reached end of
file, so pass them to the next protocol before reading the transport again.
From here on, every byte goes to wsproto, not to h11r.

A successful CONNECT works the same way: after a `2xx` response, the
connection is a tunnel
([RFC 9110 §9.3.6](https://www.rfc-editor.org/rfc/rfc9110#section-9.3.6)),
and `trailing_data` holds the first tunnelled bytes.

## Next steps

- The [`Connection` reference](../reference/connection.md) for
  `trailing_data`.
- [Handle events](../guides/events.md) for where `PAUSED` appears.
