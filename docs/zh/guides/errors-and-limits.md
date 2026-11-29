---
title: 错误、限制与宽松解析
description: 区分本地误用和对端错误，应答错误的请求，限制对端能让 h11r 缓冲的数据量，并让客户端接受格式不规范的响应。
source_commit: cd5b989
---

# 错误、限制与宽松解析

h11r 会抛出两类协议错误。本指南说明每一类的含义、出错之后还有什么可用，以及哪些限制能保护连接不受对端影响。

## 两类错误 {#two-kinds-of-error}

两者都派生自 `ProtocolError`。

- `LocalProtocolError`：你的程序请求了当前状态或分帧所不允许的操作，例如发送第二个响应头，或者发送超过 `Content-Length` 声明的主体字节。这次调用不改变任何东西，连接保持调用之前的样子。
- `RemoteProtocolError`：对端发送了无效的 HTTP，或者超出了某个入站限制。连接中对端那一侧无法再继续。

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

`max_head_bytes` 分别限制每个请求或响应的消息头、每个尾部字段节（trailer section）、每个分块长度行，以及一条消息中所有分块扩展的总量。`max_header_count` 限制每个消息头或尾部字段节中的字段数。上面的值就是默认值。无论传输层如何切分，超出限制的部分都会以同样的错误失败。

主体大小、超时、并发和传输层的背压（backpressure）由你的程序负责，`next_event()` 返回 `PAUSED` 期间收到的字节也是如此。

## 默认严格，按需宽松 {#strict-by-default-lenient-on-request}

h11r 默认与 RFC 9110 和 RFC 9112 完全一样严格：拒绝它们禁止的内容，接受它们要求接收方接受的内容，例如空的列表元素（[RFC 9110 第 5.6.1 节](https://www.rfc-editor.org/rfc/rfc9110#section-5.6.1)）。

有些服务器发送的响应头违反了语法，但浏览器和主流客户端都能容忍。客户端可以选择接受它们：

```python
connection = h11r.Connection(h11r.Role.CLIENT, lenient=True)
```

宽松模式的连接只对收到的响应：

- 丢弃不是有效字段的字段行，例如名称中含有 `/` 的行；
- 接受字段名与冒号之间的空白；
- 接受状态行各部分之间多于一个的空格。

丢弃过字段行的连接不会被复用，因为被丢弃的那一行可能正是分帧字段。请求永远不会被宽松解析：服务器如果接受格式不规范的请求，确定的请求结尾就可能与链路上另一台服务器不同，请求走私（request smuggling）正是这样发生的（[RFC 9112 第 11.2 节](https://www.rfc-editor.org/rfc/rfc9112#section-11.2)）。

## 下一步 {#next-steps}

- [错误参考](../reference/errors.md)。
- 构造函数的各项限制见 [`Connection` 参考](../reference/connection.md)。
