---
title: 处理事件
description: next_event() 会返回什么、按什么顺序返回，以及每种事件和接收状态要求你的程序做什么。
source_commit: cd5b989
---

# 处理事件

把每次收到的字节串交给 `receive_data()`，然后反复调用 `next_event()`，直到它返回一个 `ReceiveStatus`。本页列出它可能返回的结果，以及每种结果要求你的程序做什么。

## 事件与状态 {#events-and-statuses}

| `next_event()` 返回 | 含义 | 处理方式 |
| --- | --- | --- |
| `Request` | 请求的消息头（服务器） | 开始处理请求 |
| `InformationalResponse` | 1xx 响应的消息头（客户端） | 记下即可，最终响应随后到达 |
| `Response` | 最终响应的消息头（客户端） | 开始处理响应 |
| `Data` | 主体的一段 | 处理或保存 `data` |
| `EndOfMessage` | 消息已完整，附带 `trailers`（如果有） | 结束这条消息 |
| `ConnectionClosed` | 对端正常关闭了连接 | 关闭你这一端 |
| `ReceiveStatus.NEED_DATA` | 缓冲区里没有完整的事件 | 读取传输层，把字节传进来 |
| `ReceiveStatus.PAUSED` | HTTP 停在一个边界上 | 完成当前周期，或移交连接 |

一条消息总是先有消息头，然后是零个或多个 `Data` 事件，最后是 `EndOfMessage`。只有客户端会看到 `InformationalResponse`，而且只出现在最终的 `Response` 之前。

## 读取与事件并不对应 {#reads-and-events-do-not-line-up}

一次读取可能只包含一个事件的一部分，也可能包含好几条完整的消息。无论采用哪种分帧方式，一个主体都可能分成任意多个 `Data` 事件送达。要靠 `EndOfMessage` 判断消息结束，而不是靠读取的长度。

当对端使用分块传输编码时，`Data.chunk_start` 和 `Data.chunk_end` 表示这一段是否是某个分块的开头或结尾。

## 文件结束 {#end-of-file}

读取返回 `b""` 时，把它交给 `receive_data()`。如果对端在两条消息之间关闭，下一个事件是 `ConnectionClosed`。如果对端在一条已声明长度的消息中途关闭，`next_event()` 会抛出 `RemoteProtocolError`，被截断的主体永远不会被当成完整的主体（[RFC 9112 第 8 节](https://www.rfc-editor.org/rfc/rfc9112#section-8)）。

## NEED_DATA 与 PAUSED {#need_data-and-paused}

读入更多字节就能满足 `NEED_DATA`，却无法让 `PAUSED` 继续下去，所以在 `PAUSED` 时读取的循环会永远等下去。`PAUSED` 出现在：

- 服务器收完一个请求、而其响应尚未完成时；它后面可能已经缓冲了一个流水线（pipelining）请求（[复用连接](connection-reuse.md)）；
- Upgrade 或 CONNECT 成功之后，此后的字节属于另一个协议（[协议移交](../advanced/protocol-handoff.md)）。

`PAUSED` 期间收到的字节会一直留在缓冲区，直到程序采取行动。

## 标头字段与尾部字段 {#header-and-trailer-fields}

消息头和尾部字段（trailer field）都以 `Headers` 表示：按到达顺序排列的 `(name, value)` 字节对序列，重复的字段会保留。

- `headers.get("content-type")` 返回第一个值，没有则返回 `None`。
- `headers.get_all("vary")` 按顺序返回所有值。

两者匹配字段名时都不区分大小写，字段名本就如此（[RFC 9110 第 5.1 节](https://www.rfc-editor.org/rfc/rfc9110#section-5.1)）。`Headers` 对象与由相同字节对组成的元组比较时相等。

## 传输编码 {#transfer-codings}

h11r 只去掉 RFC 9112 定义的分帧。它解码 `chunked`，其他传输编码则原样留在 `Data` 的字节里交给应用：对于 `Transfer-Encoding: gzip, chunked`，主体仍是 gzip 压缩的。

最后一个传输编码不是 `chunked` 的响应没有声明长度，其主体在服务器关闭连接时结束。这种形式的请求会被拒绝，因为无法确定它在哪里结束（[RFC 9112 第 6.3 节](https://www.rfc-editor.org/rfc/rfc9112#section-6.3)）。

## 下一步 {#next-steps}

- [复用连接](connection-reuse.md)借助 `PAUSED` 让流水线响应保持顺序。
- 每个字段的说明见[事件参考](../reference/events.md)。
