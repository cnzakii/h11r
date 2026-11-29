---
title: 流式传输消息主体
description: 用分块传输编码分段发送请求主体，逐段处理，并在最后校验尾部字段。
source_commit: cd5b989
---

# 流式传输消息主体

学完本教程，你会得到这样一个程序：客户端把主体分成三段，边生成边上传；服务器用随后发送的校验和核对主体，自始至终不保存完整的主体。在这个过程中，你会看到分块传输编码和尾部字段（trailer field）。

## 准备工作 {#before-you-start}

- 完成[客户端与服务器往返](round-trip.md)。本教程沿用同一个 `h11r-tour` 目录。

## 运行上传 {#run-the-upload}

把下面的程序保存到 `h11r-tour` 中，命名为 `streaming_body.py`：

```python title="streaming_body.py"
--8<-- "examples/python/streaming_body.py"
```

运行：

```console
python streaming_body.py
```

输出如下：

```text
server started streaming /upload
server processed 12 body bytes
server processed 13 body bytes
server processed 11 body bytes
server validated Example-Checksum at EndOfMessage
client received upload response 204
streamed 36 bytes without collecting the body
```

为了把注意力集中在主体上，程序不经过套接字，而是把客户端返回的每个值直接交给服务器。下面各节逐段讲解，代码都摘自 `streaming_body.py`，无需再输入。

## 分段发送主体 {#send-the-body-in-pieces}

```python
--8<-- "examples/python/streaming_body.py:upload_wire"
```

如果客户端事先不知道主体的长度，就用 `Transfer-Encoding: chunked` 发送：每一段作为一个带有自身长度的分块发出，最后用一个长度为零的分块结束主体（[RFC 9112 第 7.1 节](https://www.rfc-editor.org/rfc/rfc9112#section-7.1)）。每次调用 `send_data()` 都立即返回一个封装好的分块，客户端可以先把它写出，再生成下一段。

只有在主体之后才知道的字段，比如这里的校验和，作为尾部字段放在最后一个分块之后发送（[RFC 9112 第 7.1.2 节](https://www.rfc-editor.org/rfc/rfc9112#section-7.1.2)）。`end_of_message()` 以参数的形式接收它们。`Trailer` 标头字段预先声明随后会出现哪些字段（[RFC 9110 第 6.6.2 节](https://www.rfc-editor.org/rfc/rfc9110#section-6.6.2)）。

## 取出已就绪的事件 {#take-the-events-that-are-ready}

```python
--8<-- "examples/python/streaming_body.py:available_events"
```

这个辅助函数不做任何 I/O。它返回已收到的字节所构成的完整事件，遇到 `NEED_DATA` 就停下，把下一次读取留给调用方。

## 每到一段就处理一段 {#process-each-piece-as-it-arrives}

```python
--8<-- "examples/python/streaming_body.py:server"
```

服务器每收到一个 `Data` 事件就更新校验和，只保留累计的字节数。尾部字段随 `EndOfMessage` 到达，排在最后一个 `Data` 事件之后，所以在这里比较校验和。`Headers.get_all()` 返回某个字段的所有值，字段名不区分大小写。

这里三段恰好对应三个事件，但传输途中可能被拆分或合并；程序必须能处理任意多个 `Data` 事件。

## 完成交换 {#finish-the-exchange}

```python
--8<-- "examples/python/streaming_body.py:response"
```

`204` 响应没有主体（[RFC 9110 第 15.3.5 节](https://www.rfc-editor.org/rfc/rfc9110#section-15.3.5)），所以服务器只发送消息头和结束。两条消息都完成后，两端都可以开始下一个周期。

## 回顾 {#recap}

- `send_data()` 返回封装好、可直接写出的每一段；使用 `Transfer-Encoding: chunked` 时，无需事先知道主体的长度。
- `end_of_message()` 发送尾部字段，`EndOfMessage.trailers` 接收它们。
- 处理任意多个 `Data` 事件，在 `EndOfMessage` 处收尾。

## 下一步 {#next-steps}

- [用 asyncio 提供服务](../guides/asyncio-server.md)在 asyncio 流 API 上运行服务器。
- [处理事件](../guides/events.md)列出所有事件和接收状态。
