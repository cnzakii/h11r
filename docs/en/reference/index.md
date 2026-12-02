---
title: Overview
description: Public Python API of h11r, organised by task.
---

# API reference

The whole API lives in the `h11r` package. Every method works on state in
memory: you pass in the bytes you read, write the bytes that the send methods
return, and read what happened from `next_event()`.

| If you need to… | Start with |
| --- | --- |
| start a connection | [`Connection`](connection.md#h11r.Connection), [`Role`](connection.md#h11r.Role) |
| feed received bytes | [`receive_data()`](connection.md#h11r.Connection.receive_data) |
| react to the peer | [`next_event()`](connection.md#h11r.Connection.next_event), the [event classes](events.md) and the waits of [`ReceiveStatus`](events.md#h11r.ReceiveStatus) |
| send a request or response | [`send_request()`](connection.md#h11r.Connection.send_request), [`send_response()`](connection.md#h11r.Connection.send_response), [`send_data()`](connection.md#h11r.Connection.send_data), [`end_of_message()`](connection.md#h11r.Connection.end_of_message) |
| send a body without copying it | [`send_data_parts()`](connection.md#h11r.Connection.send_data_parts) |
| read or pass header fields | [`Headers`](headers.md#h11r.Headers) |
| reuse the connection | the `keep_alive` attribute of [`Connection`](connection.md#h11r.Connection) |
| hand the connection to another protocol | [`ProtocolSwitched`](events.md#h11r.ProtocolSwitched) |
| handle failures | [Exceptions](errors.md) |

The Rust crate has its own API reference on
[docs.rs](https://docs.rs/h11r).
