---
title: 用 asyncio 提供服务
description: 把服务器端 Connection 接到 asyncio 流 API 上，处理背压、100 Continue、主体大小限制、超时、协议错误和长连接。
---

# 用 asyncio 提供服务

本指南把服务器端的 `Connection` 接到 asyncio 流 API 上。同样的规则适用于任何传输层：只在 h11r 需要时读取，把文件结束（EOF）传进去，按顺序写出返回的每个字节，超时和各种限制留在你自己的代码里。

## 运行服务器 {#run-the-server}

把下面的程序保存为 `asyncio_server.py`：

```python title="asyncio_server.py"
--8<-- "examples/python/asyncio_server.py"
```

启动它，并让它保持运行：

```console
python asyncio_server.py
```

在另一个终端里请求页面、回显主体，并发送 `HEAD`：

```console
curl -v http://127.0.0.1:8080/
curl -v --data-binary 'hello' http://127.0.0.1:8080/echo
curl -I http://127.0.0.1:8080/
```

[`asyncio.start_server()`](https://docs.python.org/3/library/asyncio-stream.html#asyncio.start_server) 为每个接受的连接在新任务中运行 `handle_connection()`，每个任务各自创建一个 `Connection`。按 Ctrl+C 停止服务器。

## 只在 h11r 需要数据时读取 {#read-only-when-h11r-needs-data}

```python
--8<-- "examples/python/asyncio_server.py:next_event"
```

循环先调用 `next_event()`，只在 `NEED_DATA` 时才等待读取：一次读取可能包含多个事件，甚至多个流水线（pipelining）请求。到达文件结束时，`StreamReader.read()` 返回 `b""`，它和其他读取结果一样交给 `receive_data()`。h11r 没有时钟，所以空闲超时由包在读取外面的 `asyncio.wait_for()` 实现。

## 按顺序写出，并等待传输层 {#write-in-order-and-wait-for-the-transport}

```python
--8<-- "examples/python/asyncio_server.py:write"
```

`StreamWriter.write()` 只是把字节放进缓冲区；当传输层的缓冲区超过高水位时，`drain()` 会等待，于是慢速客户端只会拖慢它自己的任务，而不会占满内存（[asyncio 流](https://docs.python.org/3/library/asyncio-stream.html#asyncio.StreamWriter.drain)）。一个任务里的所有协议调用都按顺序进行，其他任务不会碰同一个 `Connection`。

## 读取一个请求 {#read-one-request}

```python
--8<-- "examples/python/asyncio_server.py:read_request"
```

发送 `Expect: 100-continue` 的客户端会先等待一个中间响应，再发送主体（[RFC 9110 第 10.1.1 节](https://www.rfc-editor.org/rfc/rfc9110#section-10.1.1)）。`client_is_waiting_for_100_continue` 告诉你何时该发送 `100 Continue`。

主体大小限制属于应用，而不属于 h11r。`content_length`（即 `Content-Length` 声明的长度）超过 `MAX_REQUEST_BODY` 的请求，会在服务器发送 `100 Continue` 之前就被拒绝，因此客户端不会发送一个注定被拒的主体。从 `content_length` 读取长度，而不是自己解析这个字段，也能正确处理 `Content-Length: 5, 5` 这样合法的列表。分块主体的 `content_length` 为 `None`，服务器就累计每个 `Data` 事件的字节数，一旦超过限制就停止。在任何 `Request` 之前出现的 `ConnectionClosed`，说明客户端关闭了一条空闲连接，循环随之正常结束。

## 应对错误和超时 {#answer-errors-and-timeouts}

```python
--8<-- "examples/python/asyncio_server.py:errors"
```

每种失败都得到一个最终响应，随后关闭连接。

- 主体超过限制时，服务器停止读取并发送 `Connection: close`，因为主体的其余部分仍在路上。
- 读取超时时，发送 `408`。h11r 在任何 `408` 响应之后都会关闭连接。
- `RemoteProtocolError` 表示客户端发送了无效的 HTTP。它的 `suggested_status_code` 是合适的应答状态码（如果有的话），h11r 会给这个响应加上 `Connection: close`。

[错误、限制与宽松解析](errors-and-limits.md)说明了哪些错误发生后连接仍然可用。

## 决定是否复用连接 {#decide-whether-to-reuse-the-connection}

```python
--8<-- "examples/python/asyncio_server.py:reuse"
```

每次交换之后，`keep_alive` 表示这条连接上能否继续 HTTP。为假时关闭传输层；否则继续循环，读取下一个请求，包括与上一个请求在同一次读取中到达的请求。响应结束时，连接就已经开始了下一个周期。[复用连接](connection-reuse.md)对这两种情况都有说明。

## 推送式传输 {#push-style-transports}

上面的服务器是拉取式的：只在 `NEED_DATA` 时读取。基于协议的传输，例如 `asyncio.Protocol`，则会在字节到达时主动推送进来。如果应用处理主体的速度比对端发送得慢，收到的字节就会在 h11r 内部堆积。`buffered_nbytes` 给出它们的长度，适配器可以在每次 `receive_data()` 之后检查：

- 超过高水位时，暂停读取（`transport.pause_reading()`）。
- `next_event()` 把它降到低水位以下后，恢复读取。
- 遇到 `NEED_DATA` 时，即使仍高于水位也要恢复读取：尚未完整的消息头、分块长度行或尾部字段节（trailer section）无法被消费。用 `max_head_bytes` 限制它们能增长到多大。
- 遇到 `NEED_RESPONSE` 时保持暂停：响应发完之前，再多的字节也没有用。

主体字节随 `Data` 事件被取走而离开缓冲区，所以适配器不需要自己记账。

## 适配器检查清单 {#adapter-checklist}

一个完整的适配器应当：

- 每条传输连接创建一个 `Connection`；
- 在再次读取之前取完已缓冲的事件；
- 在文件结束时把 `b""` 传给 `receive_data()`；
- 处理其角色可能遇到的每一种事件和等待；
- 按顺序写出每一次发送的结果；
- 自行施加主体大小、超时和并发限制；
- 交换之后若 `keep_alive` 为假就关闭传输层；
- 遇到 `ConnectionClosed`、`ProtocolSwitched` 或 `RemoteProtocolError` 之后不再轮询；
- 协议切换之后把 `ProtocolSwitched.trailing_data` 交给下一个协议；
- 把 `RemoteProtocolError` 与 `LocalProtocolError` 分开捕获。

## 下一步 {#next-steps}

- [处理事件](events.md)列出所有事件和等待。
- [复用连接](connection-reuse.md)介绍长连接和流水线。
