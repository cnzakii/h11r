---
title: 错误、限制与宽松解析
description: 区分本地误用和对端错误，应答错误的请求，限制对端能让 h11r 缓冲的数据量，并让客户端接受格式不规范的响应。
---

# 错误、限制与宽松解析

h11r 会抛出两类协议错误。本指南说明每一类的含义、出错之后还有什么可用，以及哪些限制能保护连接不受对端影响。

## 两类错误 {#two-kinds-of-error}

两者都派生自 `ProtocolError`。

- `LocalProtocolError`：你的程序请求了当前状态或分帧所不允许的操作，例如发送第二个响应的消息头，或者发送超过 `Content-Length` 声明的主体字节。这次调用不改变任何东西，连接保持调用之前的样子。
- `RemoteProtocolError`：对端发送了无效的 HTTP，或者超出了某个入站限制。连接中对端那一侧无法再继续，所以再次调用 `next_event()` 或 `receive_data()` 会抛出 `LocalProtocolError`。

## 区分对端错误 {#tell-peer-failures-apart}

`RemoteProtocolError` 的 `kind` 是一个 `ErrorKind` 成员，给失败分类，程序无需解析错误消息就能据此处理：

| 类别 | 对端的行为 | 服务器的建议状态码 |
| --- | --- | --- |
| `MALFORMED` | 起始行、字段、请求目标或 `Host` 违反语法 | 400 |
| `FRAMING` | 发来的长度不可信：`Content-Length` 与 `Transfer-Encoding` 无效或相互冲突，或者分块损坏 | 400 |
| `UNSUPPORTED` | 对请求使用了 `chunked` 以外的传输编码 | 501 |
| `TOO_LARGE` | 超出 `max_head_bytes` 或 `max_header_count` | 请求行超限为 414，消息头超限为 431，其余为 400 |
| `TRUNCATED` | 在一条消息中途关闭连接 | 400 |
| `NO_RESPONSE` | 在请求之后、响应的第一个字节之前关闭连接（客户端） | |
| `UNEXPECTED` | 发送了当前状态不允许的消息，例如不对应任何请求的字节，或所选协议不在提议之列的 `101` | 400 |

服务器关闭了连接池中的空闲连接时，客户端在这条连接上得到的就是 `NO_RESPONSE`：请求从未得到应答，如果它是幂等的，客户端可以在新连接上重新发送（[RFC 9110 第 9.2.2 节](https://www.rfc-editor.org/rfc/rfc9110#section-9.2.2)）。`TRUNCATED` 表示已经收到部分响应，服务器可能已经处理了这个请求。

## 应答错误的请求 {#answer-a-bad-request}

遇到 `RemoteProtocolError` 之后，服务器仍可以发送一个最终响应。如果 `suggested_status_code` 不是 `None`，就用它作为状态码，然后关闭传输层。h11r 会给这个响应加上 `Connection: close`。[用 asyncio 提供服务](asyncio-server.md#answer-errors-and-timeouts)在服务器循环中演示了这一点。

## 入站限制 {#inbound-limits}

每个连接都会限制对端能让它缓冲多少数据：

```python
connection = h11r.Connection(
    h11r.Role.SERVER,
    max_head_bytes=64 * 1024,
    max_header_count=100,
)
```

`max_head_bytes` 分别限制每个请求或响应的消息头、每个尾部字段节（trailer section）、每个分块长度行，以及一条消息中所有分块扩展的总量。`max_header_count` 限制每个消息头或尾部字段节中的字段数。上面的值就是默认值。超出限制的那一段内容无论被传输层如何切分，都会以同样的错误失败。

主体大小、超时、并发和传输层的背压（backpressure）由你的程序负责，`next_event()` 返回 `NEED_RESPONSE` 期间收到的字节也是如此。要在读取主体之前拒绝过大的主体，可以检查 `Request` 事件的 `content_length`，并以 413 应答。

## 默认严格，按需宽松 {#strict-by-default-lenient-on-request}

h11r 默认与 RFC 9110 和 RFC 9112 完全一样严格：拒绝它们禁止的内容，接受它们要求接收方接受的内容，例如空的列表元素（[RFC 9110 第 5.6.1 节](https://www.rfc-editor.org/rfc/rfc9110#section-5.6.1)）。

有些服务器发送的响应违反了语法，但浏览器和主流客户端都能容忍。客户端可以选择接受它们：

```python
connection = h11r.Connection(h11r.Role.CLIENT, lenient=True)
```

宽松模式的连接只对收到的响应：

- 丢弃不是有效字段的字段行，例如名称中含有 `/` 的行；
- 接受字段名与冒号之间的空白；
- 接受状态行各部分之间多于一个的空格；
- 接受分块长度行末尾的空格和制表符，例如 `5 \r\n`。

这些都不会改变消息的结尾位置。丢弃过字段行的连接不会被复用，因为被丢弃的那一行可能正是分帧字段。请求永远不会被宽松解析：服务器如果接受格式不规范的请求，确定的请求结尾就可能与链路上另一台服务器不同，请求走私（request smuggling）正是这样发生的（[RFC 9112 第 11.2 节](https://www.rfc-editor.org/rfc/rfc9112#section-11.2)）。

### 同时带有 Transfer-Encoding 和 Content-Length {#transfer-encoding-with-content-length}

同时带有 `Transfer-Encoding` 和 `Content-Length` 的响应默认会失败。RFC 9112 规定以 `Transfer-Encoding` 为准，但也指出这样的消息“可能意味着请求走私……或响应拆分（response splitting）的企图……应当作为错误处理”（[RFC 9112 第 6.3 节](https://www.rfc-editor.org/rfc/rfc9112#section-6.3)）。接受它会改变消息的分帧方式，所以它有自己的选项，与 `lenient` 相互独立：

```python
connection = h11r.Connection(
    h11r.Role.CLIENT, transfer_encoding_overrides_content_length=True
)
```

此时由 `Transfer-Encoding` 为响应分帧，`Content-Length` 无论取什么值都会被忽略，因此对分块内容，`Response` 事件的 `content_length` 为 `None`；该字段仍保留在 `headers` 中，所以代理在转发响应之前必须把它删掉。之后连接不再复用：`keep_alive` 变为假。关闭连接只损失复用，从不影响互操作性，这与 Go 一致，而 curl 和 hyper 会继续复用连接。带有 `Transfer-Encoding` 的 HTTP/1.0 响应仍然失败（[RFC 9112 第 6.1 节](https://www.rfc-editor.org/rfc/rfc9112#section-6.1)），同时带有这两个字段的请求始终会被拒绝，因此该选项对服务器端连接没有任何影响。

## 下一步 {#next-steps}

- [错误参考](../reference/errors.md)。
- 构造函数的各项限制见 [`Connection` 参考](../reference/connection.md)。
