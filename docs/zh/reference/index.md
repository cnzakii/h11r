---
title: 概览
description: h11r 的公开 Python API，按任务组织。
---

# API 参考

整个 API 都在 `h11r` 包中。所有方法都只处理内存中的状态：读到的字节由你传入，发送方法返回的字节由你写出，发生了什么则从 `next_event()` 读取。

| 要做的事 | 入口 |
| --- | --- |
| 建立连接 | [`Connection`](connection.md#h11r.Connection)、[`Role`](connection.md#h11r.Role) |
| 交付收到的字节 | [`receive_data()`](connection.md#h11r.Connection.receive_data) |
| 应对对端的行为 | [`next_event()`](connection.md#h11r.Connection.next_event)、[事件类](events.md)和 [`ReceiveStatus`](events.md#h11r.ReceiveStatus) 的两种等待 |
| 发送请求或响应 | [`send_request()`](connection.md#h11r.Connection.send_request)、[`send_response()`](connection.md#h11r.Connection.send_response)、[`send_data()`](connection.md#h11r.Connection.send_data)、[`end_of_message()`](connection.md#h11r.Connection.end_of_message) |
| 发送主体而不复制 | [`send_data_parts()`](connection.md#h11r.Connection.send_data_parts) |
| 读取或传入标头字段 | [`Headers`](headers.md#h11r.Headers) |
| 复用连接 | [`Connection`](connection.md#h11r.Connection) 的 `keep_alive` 属性 |
| 把连接交给另一个协议 | [`ProtocolSwitched`](events.md#h11r.ProtocolSwitched) |
| 处理失败 | [异常](errors.md) |

Rust crate 另有自己的 API 参考，见 [docs.rs](https://docs.rs/h11r)。
