---
title: Events
description: The events and waits that Connection.next_event() returns.
---

# Events

`Connection.next_event()` returns one of these events, or a `ReceiveStatus`
wait when no event is ready. Each event is an immutable object with a readable
`repr()`, and every event class supports `match` on its fields.
[Handle events](../guides/events.md) describes what each one asks of your
program.

::: h11r.Event

## Message heads

::: h11r.Request
    options:
      members: false

::: h11r.InformationalResponse
    options:
      members: false

::: h11r.Response
    options:
      members: false

## Body and end

::: h11r.Data
    options:
      members: false

::: h11r.EndOfMessage
    options:
      members: false

## Connection

::: h11r.ConnectionClosed
    options:
      members: false

::: h11r.ProtocolSwitched
    options:
      members: false

## Waits

::: h11r.ReceiveStatus
    options:
      members: false

::: h11r.NEED_DATA

::: h11r.NEED_RESPONSE
