---
title: 复用连接
description: 在一条连接上承载多次交换，判断何时允许复用，并按顺序应答流水线请求。
---

# 复用连接

一条 HTTP/1.1 连接可以依次承载多次交换（[RFC 9112 第 9.3 节](https://www.rfc-editor.org/rfc/rfc9112#section-9.3)），h11r 把每次交换称为一个周期。本指南说明一个周期之后何时可以开始下一个，以及服务器如何应答客户端不等响应就连续发出的请求。

## 运行流水线示例 {#run-the-pipelining-example}

把下面的程序保存为 `pipelining.py`：

```python title="pipelining.py"
--8<-- "examples/python/pipelining.py"
```

运行：

```console
python pipelining.py
```

输出如下：

```text
server is handling /one
server is now handling /two
both pipelined responses were sent in request order
```

## 下一个周期自动开始 {#the-next-cycle-starts-by-itself}

每次交换之后，检查 `keep_alive`：

- 为假时，关闭传输层；
- 否则继续即可：客户端发送下一个请求，服务器调用 `next_event()` 读取下一个请求。

不需要做任何重置。`keep_alive` 为真时，完成这次交换的那次调用会开始下一个周期：如果你的消息后结束，就是 `end_of_message()`；如果对端的消息后结束，就是返回对端 `EndOfMessage` 的那次 `next_event()`。这次调用返回时，`local_state` 和 `peer_state` 都已回到 `State.IDLE`。

以下情况会让 `keep_alive` 变为假：任一条消息带有 `Connection: close`，HTTP/1.0 消息缺少 `Connection: keep-alive`，响应主体以关闭连接结束，客户端收到文件结束（EOF），发生协议错误，或者连接切换到了另一个协议。这些都遵循 [RFC 9112 第 9.3 节](https://www.rfc-editor.org/rfc/rfc9112#section-9.3)的长连接（keep-alive）规则。一旦为假，它就不会再变回真。

`local_state` 和 `peer_state` 显示两端各自所处的阶段，适合用在日志和测试里。驱动一条连接并不需要它们：事件、两种等待和 `keep_alive` 就够了。

## 按顺序应答流水线请求 {#answer-pipelined-requests-in-order}

客户端可以不等每个响应就连续发送多个请求，即流水线（pipelining），但服务器必须按请求到达的顺序发送响应（[RFC 9112 第 9.3.2 节](https://www.rfc-editor.org/rfc/rfc9112#section-9.3.2)）。这里两个请求在一次写入中到达：

```python
--8<-- "examples/python/pipelining.py:pipeline"
```

第二个请求已经在 h11r 的缓冲区里，但 `next_event()` 不会返回它，而是一直返回 `NEED_RESPONSE`，直到第一个响应完成：

```python
--8<-- "examples/python/pipelining.py:need_response"
```

第一个响应的 `end_of_message()` 完成了第一次交换，此后 `next_event()` 才返回第二个请求：

```python
--8<-- "examples/python/pipelining.py:second"
```

因此，只要服务器一次处理一个请求，就不可能打乱响应的顺序。

## 客户端不使用流水线 {#clients-do-not-pipeline}

客户端连接会等每个响应到达后才发送下一个请求。完整响应之后到达的字节不是对任何请求的应答，客户端也就无法再判断消息从哪里开始（[RFC 9112 第 9.2 节](https://www.rfc-editor.org/rfc/rfc9112#section-9.2)）。客户端连接一收到这样的字节，`keep_alive` 就变为假，下一次 `next_event()` 会抛出 `RemoteProtocolError`。在它们之前的那个响应已经完整交付。仅由空行（CRLF）构成的字节会被直接丢弃。

## 在请求主体到齐之前响应 {#respond-before-the-request-body-has-arrived}

服务器可以在读完整个请求主体之前就发送响应，例如提前拒绝一次上传。此后它必须读完主体的其余部分，或者在响应之后关闭连接（[RFC 9112 第 9.3 节](https://www.rfc-editor.org/rfc/rfc9112#section-9.3)）：

- 要复用连接，就继续读取，直到 `EndOfMessage`；主体读完之后，下一个周期才会开始。
- 要关闭连接，就在响应中带上 `Connection: close`，并在响应之后关闭传输层。

只有当主体的其余部分不可能再到达时，h11r 才会自行加上 `Connection: close`：客户端已经关闭，或者它正在等待 `100 Continue` 而服务器始终没有发送。

## 下一步 {#next-steps}

- [错误、限制与宽松解析](errors-and-limits.md)介绍会结束连接的各种失败。
- [用 asyncio 提供服务](asyncio-server.md)把是否复用的判断放进服务器循环。
