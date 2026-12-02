---
title: Your first request
description: Install h11r, then build the bytes of an HTTP/1.1 request and turn a response into events.
---

# Send your first HTTP/1.1 request

By the end of this tutorial you will have a Python script in which an
HTTP/1.1 client builds the bytes of `GET /hello` and reads a `200` response
with a short body. No socket is opened: the response is a fixed byte string,
so you see exactly what crosses the boundary between your code and h11r.

## Before you start

- CPython 3.11 or newer, and a terminal.

## Install h11r

Create a directory for the tutorials and install h11r there. Every script on
these pages goes in this directory.

=== "uv"

    ```console
    uv init --bare h11r-tour
    cd h11r-tour
    uv add h11r
    ```

    The tutorials run scripts with `python`; in a uv project, type `uv run`
    in its place, as in `uv run first_client.py`.

=== "pip"

    ```console
    mkdir h11r-tour
    cd h11r-tour
    python -m venv .venv
    source .venv/bin/activate
    python -m pip install h11r
    ```

    On Windows, activate the environment with `.venv\Scripts\activate`.

Wheels are published for Linux (glibc and musl), macOS and Windows, so
installing on those needs no Rust toolchain.

## Run the request

Save this program as `first_client.py` in `h11r-tour`:

```python title="first_client.py"
--8<-- "examples/python/first_client.py"
```

Run it:

```console
python first_client.py
```

It prints:

```text
client would send:
GET /hello HTTP/1.1
Host: example.test

client received 200 with b'Hello from h11r!\n'
```

The next three sections explain the program part by part. Their code is
copied from `first_client.py`, so there is nothing more to type.

## Build the request bytes

```python
--8<-- "examples/python/first_client.py:request"
```

A `Connection` holds one side of one HTTP/1.1 connection; `Role.CLIENT`
makes it the side that sends requests and receives responses.

`send_request()` takes the method, the target and the header fields, and
returns the request head as bytes. Every HTTP/1.1 request carries a `Host`
field ([RFC 9112 §3.2](https://www.rfc-editor.org/rfc/rfc9112#section-3.2)).
`end_of_message()` ends the request. This one has no body, so it adds no
bytes, but the call still moves the client to the state where it waits for
the response.

Nothing has been sent: a real client writes the returned bytes to its socket,
in the order the calls returned them.

## Pass in the response bytes

```python
--8<-- "examples/python/first_client.py:response"
```

The response here is a fixed byte string that an iterator hands out on
request, standing in for a socket. The status line, the header fields and the
empty line form the response head; `Content-Length: 17` says the body is the
next 17 bytes
([RFC 9112 §6.3](https://www.rfc-editor.org/rfc/rfc9112#section-6.3)).

## Read the events

```python
--8<-- "examples/python/first_client.py:events"
```

`next_event()` returns what the received bytes meant, one event at a time:
`Response` for the head, `Data` for a piece of the body, and `EndOfMessage`
when the response is complete. A body can arrive as any number of `Data`
events, so the program collects them until `EndOfMessage`. Events support
`match` on their fields.

`h11r.NEED_DATA` means h11r holds no complete event, so the program
reads from the transport and passes what it got to `receive_data()`. It is
the only point at which a client reads. An empty read marks end of file, after
which h11r reports `ConnectionClosed`, or an error if the response was cut
short.

## Recap

- One `Connection` per side, created for its `Role`.
- `send_request()` and `end_of_message()` return the bytes to write.
- Bytes you read go to `receive_data()`, and `next_event()` tells you what they
  meant. Read again only on `NEED_DATA`.

## Next steps

- [Run a client/server round trip](round-trip.md) adds the server side and a
  real byte stream.
- The [`Connection` reference](../reference/connection.md), and the
  [events reference](../reference/events.md) for the events used here.
