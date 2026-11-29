---
title: 客户端与服务器往返
description: 让客户端和服务器通过真实的字节流通信，回显请求主体，并为下一个请求准备好连接。
source_commit: cd5b989
---

# 完成一次客户端与服务器的往返

学完本教程，你会得到这样一个程序：客户端发送带主体的 `POST /echo`，服务器把主体原样发回，最后两端都在同一条连接上为下一个请求做好准备。字节经由一对真实的套接字传递，所以一次读取可能只拿到消息的一部分，也可能同时拿到好几条消息。

## 准备工作 {#before-you-start}

- 完成[第一个请求](first-request.md)。本教程沿用同一个 `h11r-tour` 目录。

## 运行往返 {#run-the-round-trip}

把下面的程序保存到 `h11r-tour` 中，命名为 `round_trip.py`：

```python title="round_trip.py"
--8<-- "examples/python/round_trip.py"
```

运行：

```console
python round_trip.py
```

输出如下：

```text
server received POST /echo
client received 200 with b'ping'
connection is ready for another request
```

`socket.socketpair()` 在同一个进程里返回两个相连的套接字，所以既不打开端口，也不连接任何服务器。下面各节按程序的执行顺序讲解，代码都摘自 `round_trip.py`，无需再输入。

## 创建传输和两个端点 {#create-the-transport-and-both-endpoints}

```python
--8<-- "examples/python/round_trip.py:setup"
```

写入 `client_socket` 的字节从 `server_socket` 读出，反之亦然。每一端各有自己的 `Connection`：两个对象不共享任何状态，各自从自己这一端跟踪同一次交换。

## 发送请求 {#send-the-request}

```python
--8<-- "examples/python/round_trip.py:request"
```

请求由消息头、主体和结束三部分组成，每次调用返回对应部分的字节。`Content-Length: 4` 告诉服务器主体在哪里结束（[RFC 9112 第 6.3 节](https://www.rfc-editor.org/rfc/rfc9112#section-6.3)）。

按返回的顺序写出每一个返回值。每次调用都已经更新了客户端的状态；如果丢掉或打乱了某些字节，客户端记录的就会是一条服务器从未收到的消息。

## 只在 h11r 需要数据时读取 {#read-only-when-h11r-needs-data}

```python
--8<-- "examples/python/round_trip.py:next_event"
```

先向 h11r 要事件，再读套接字。一次 `recv()` 可能已经带来了好几个事件，这时再去读，可能会一直阻塞。`ReceiveStatus.NEED_DATA` 表示缓冲区里没有完整的事件，只有这时辅助函数才去读取。

对端关闭时，`recv()` 返回 `b""`。把它交给 `receive_data()`，h11r 就能区分正常关闭和被截断的消息。

## 服务器接收请求 {#receive-the-request-on-the-server}

```python
--8<-- "examples/python/round_trip.py:receive_request"
```

服务器先看到 `Request`，然后是任意多个 `Data` 事件，最后是 `EndOfMessage`。`Data` 事件的个数取决于传输层如何切分字节，所以服务器一直收集主体，直到 `EndOfMessage`。`ConnectionClosed` 表示客户端在请求结束前就关闭了连接。

`PAUSED` 是另一种 `ReceiveStatus`：在请求或响应的结尾，h11r 会停下来，直到当前交换完成为止，再多的字节也无法让它继续。[复用连接](../guides/connection-reuse.md)展示了它出现的场合。

## 发送响应 {#send-the-response}

```python
--8<-- "examples/python/round_trip.py:response"
```

服务器回显收集到的主体。`Content-Length` 同样标出主体的结尾，这样响应之后连接仍可复用。

## 客户端接收响应 {#receive-the-response-on-the-client}

```python
--8<-- "examples/python/round_trip.py:client"
```

`receive_response()` 在客户端上沿用同样的模式。它还接受 `InformationalResponse`：最终响应之前可能先到达 1xx 响应（[RFC 9110 第 15.2 节](https://www.rfc-editor.org/rfc/rfc9110#section-15.2)），客户端不能把它误当成最终响应。

## 为下一个请求做准备 {#prepare-for-the-next-request}

```python
--8<-- "examples/python/round_trip.py:reuse"
```

一条 HTTP/1.1 连接可以依次承载多个请求和响应（[RFC 9112 第 9.3 节](https://www.rfc-editor.org/rfc/rfc9112#section-9.3)）。请求和响应都完成后，`start_next_cycle()` 让两端回到 `State.IDLE`；套接字保持打开。

想看主体如何传递，可以修改请求中高亮的两行，改为发送 `b"hello"`，并把 `Content-Length` 改成 `5`：

```python hl_lines="7 10"
--8<-- "examples/python/round_trip.py:request"
```

再运行一次程序，第二行的结尾就变成了 `b'hello'`。

## 回顾 {#recap}

- 先调用 `next_event()`，只在 `NEED_DATA` 时读取传输层。
- 传输层读到文件结束（EOF）时，把 `b""` 交给 `receive_data()`。
- 主体可能分成任意多个 `Data` 事件送达；`EndOfMessage` 表示消息结束。
- 两条消息都完成后，`start_next_cycle()` 复用连接。

## 下一步 {#next-steps}

- [流式传输消息主体](streaming-body.md)分段发送和接收主体，并带上尾部字段（trailer field）。
- [用 asyncio 提供服务](../guides/asyncio-server.md)把同样的循环放到 asyncio 流 API 上。
