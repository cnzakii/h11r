---
title: Connection
description: HTTP/1.1 连接对象及其角色和状态。
source_commit: cd5b989
---

# Connection

一个 `Connection` 代表一条 HTTP/1.1 连接的一端，扮演客户端或服务器角色。它的属性列在类的说明中；`next_event()` 会返回什么，见[处理事件](../guides/events.md)。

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

## 角色与状态 {#roles-and-states}

::: h11r.Role
    options:
      members: false

::: h11r.State
    options:
      members: false
