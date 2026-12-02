---
title: 处理事件
description: next_event() 会返回什么、按什么顺序返回，以及每种事件和每种等待要求你的程序做什么。
---

# 处理事件

把每次收到的字节串交给 `receive_data()`，然后反复调用 `next_event()`，直到它返回一个等待。本页列出它可能返回的结果，以及每种结果要求你的程序做什么。

## 事件、等待与终点 {#events-waits-and-the-end}

`next_event()` 的返回结果分为三类。

事件表示一件已经发生的事，并带有数据。每个事件只返回一次：

| 事件 | 含义 | 处理方式 |
| --- | --- | --- |
| `Request` | 请求的消息头（服务器） | 开始处理请求 |
| `InformationalResponse` | 1xx 响应的消息头（客户端） | 记下即可，最终响应随后到达 |
| `Response` | 最终响应的消息头（客户端） | 开始处理响应 |
| `Data` | 主体的一段 | 处理或保存 `data` |
| `EndOfMessage` | 消息已完整，附带 `trailers`（如果有） | 结束这条消息 |
| `ConnectionClosed` | 对端正常关闭了连接 | 关闭你这一端 |
| `ProtocolSwitched` | 连接已交给另一个协议 | 把 `trailing_data` 和传输层交给它 |

等待表示现在没有事件，并说明原因。原因消失之前，它会一再返回：

| 等待 | 含义 | 处理方式 |
| --- | --- | --- |
| `NEED_DATA` | 缓冲区里没有完整的事件 | 读取传输层，把字节传进来 |
| `NEED_RESPONSE` | 服务器还欠着响应；仅服务器 | 把响应发完，不要读取 |

`next_event()` 返回 `ConnectionClosed` 或 `ProtocolSwitched`，或者抛出 `RemoteProtocolError` 之后，HTTP 就结束了。此后 `next_event()` 和 `receive_data()` 都会抛出 `LocalProtocolError`。

一条消息总是先有消息头，然后是零个或多个 `Data` 事件，最后是 `EndOfMessage`。只有客户端会看到 `InformationalResponse`，而且只出现在最终的 `Response` 之前。

用 `match` 可以在一处处理这三类结果：

```python
match connection.next_event():
    case h11r.Request() as request:
        ...
    case h11r.Data(data):
        ...
    case h11r.EndOfMessage():
        ...
    case h11r.NEED_DATA:
        connection.receive_data(transport.recv(65536))
    case h11r.NEED_RESPONSE:
        ...  # finish sending the response
    case h11r.ConnectionClosed() | h11r.ProtocolSwitched():
        ...  # HTTP is over: stop polling
```

`h11r.NEED_DATA` 和 `h11r.NEED_RESPONSE` 就是 `ReceiveStatus` 的两个成员，只是名字更短。

## 读取与事件并不对应 {#reads-and-events-do-not-line-up}

一次读取可能只包含一个事件的一部分，也可能包含好几条完整的消息。无论采用哪种分帧方式，一个主体都可能分成任意多个 `Data` 事件送达。要靠 `EndOfMessage` 判断消息结束，而不是靠读取的长度。

当对端使用分块传输编码时，`Data.chunk_start` 和 `Data.chunk_end` 表示这一段是否是某个分块的开头或结尾。多数程序可以忽略它们。

## 文件结束 {#end-of-file}

读取返回 `b""` 时，把它交给 `receive_data()`。如果对端在两条消息之间关闭，下一个事件是 `ConnectionClosed`。如果对端在一条已声明长度的消息中途关闭，`next_event()` 会抛出 `RemoteProtocolError`，被截断的主体永远不会被当成完整的主体（[RFC 9112 第 8 节](https://www.rfc-editor.org/rfc/rfc9112#section-8)）。

## NEED_DATA 与 NEED_RESPONSE {#need_data-and-need_response}

读入更多字节就能满足 `NEED_DATA`，却满足不了 `NEED_RESPONSE`，所以在 `NEED_RESPONSE` 时读取的循环会永远等下去。只有服务器会看到 `NEED_RESPONSE`，它只有一个含义：请求已经完整，而响应还没有发完。这出现在两种情况下：

- 当前请求后面已经缓冲了一个流水线（pipelining）请求，响应结束后它才会交付（[复用连接](connection-reuse.md)）；
- 请求提出了 Upgrade 或 CONNECT 切换，服务器用 `101` 或 `2xx` 响应接受，或用其他最终响应拒绝（[协议移交](../advanced/protocol-handoff.md)）。

这期间收到的字节会一直留在缓冲区。如果服务器收完一个请求后看到的是 `NEED_DATA`，它可以一边准备响应一边继续读取，例如用来发现对端已经关闭。

## 最后一个事件之后 {#after-the-last-event}

`ConnectionClosed` 和 `ProtocolSwitched` 都是一条连接的最后一个事件。`ProtocolSwitched` 出现在 `101` 响应之后，或 CONNECT 的 `2xx` 响应之后，并带有 HTTP 边界之后收到的字节。`RemoteProtocolError` 同样会终止 HTTP 输入，不过服务器在它之后仍可以发送一个错误响应（[错误、限制与宽松解析](errors-and-limits.md)）。

在这之后再轮询连接或向它传入字节，是调用方程序的错误，因此会抛出 `LocalProtocolError`，并且不改变任何东西。

## 标头字段与尾部字段 {#header-and-trailer-fields}

消息头和尾部字段（trailer field）都以 `Headers` 表示：按到达顺序排列的 `(name, value)` 字节对序列，重复的字段会保留。

- `headers.get("content-type")` 返回第一个值，没有则返回 `None`。
- `headers.get_all("vary")` 按顺序返回所有值。

两者匹配字段名时都不区分大小写，字段名本就如此（[RFC 9110 第 5.1 节](https://www.rfc-editor.org/rfc/rfc9110#section-5.1)）。`Headers` 对象与由相同字节对组成的元组比较时相等。

## 传输编码 {#transfer-codings}

h11r 只去掉 RFC 9112 定义的分帧。它解码 `chunked`，其他传输编码则原样留在 `Data` 的字节里交给应用：对于 `Transfer-Encoding: gzip, chunked`，主体仍是 gzip 压缩的。

最后一个传输编码不是 `chunked` 的响应没有声明长度，其主体在服务器关闭连接时结束。这种形式的请求会被拒绝，因为无法确定它在哪里结束（[RFC 9112 第 6.3 节](https://www.rfc-editor.org/rfc/rfc9112#section-6.3)）。

## 下一步 {#next-steps}

- [复用连接](connection-reuse.md)借助 `NEED_RESPONSE` 让流水线响应保持顺序。
- 每个字段的说明见[事件参考](../reference/events.md)。
