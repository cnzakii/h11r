---
title: Connection
description: The HTTP/1.1 connection object, its roles and its states.
---

# Connection

A `Connection` holds one side of one HTTP/1.1 connection, in the client or
server role. Its attributes are listed in its description; see
[Handle events](../guides/events.md) for what `next_event()` returns.

::: h11r.Connection
    options:
      members:
        - receive_data
        - next_event
        - send_request
        - send_informational_response
        - send_response
        - send_data
        - send_data_parts
        - end_of_message
        - start_next_cycle
        - close

## Roles and states

::: h11r.Role
    options:
      members: false

::: h11r.State
    options:
      members: false
