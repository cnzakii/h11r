---
title: 事件
description: Connection.next_event() 返回的事件和等待。
---

# 事件

`Connection.next_event()` 返回下列事件之一；没有就绪的事件时，返回一个 `ReceiveStatus` 等待。每个事件都是不可变对象，`repr()` 清晰易读，所有事件类都支持按字段 `match`。每种事件要求你的程序做什么，见[处理事件](../guides/events.md)。

::: h11r.Event

## 消息头 {#message-heads}

::: h11r.Request
    options:
      members: false

::: h11r.InformationalResponse
    options:
      members: false

::: h11r.Response
    options:
      members: false

## 主体与结束 {#body-and-end}

::: h11r.Data
    options:
      members: false

::: h11r.EndOfMessage
    options:
      members: false

## 连接 {#connection}

::: h11r.ConnectionClosed
    options:
      members: false

::: h11r.ProtocolSwitched
    options:
      members: false

## 等待 {#waits}

::: h11r.ReceiveStatus
    options:
      members: false

::: h11r.NEED_DATA

::: h11r.NEED_RESPONSE
