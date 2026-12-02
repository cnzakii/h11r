---
title: 第一个请求
description: 安装 h11r，然后构造一个 HTTP/1.1 请求的字节，并把响应转换为事件。
---

# 发送第一个 HTTP/1.1 请求

学完本教程，你会得到一个 Python 脚本：其中的 HTTP/1.1 客户端构造出 `GET /hello` 的字节，再读取一个带简短主体的 `200` 响应。整个过程不打开任何套接字，响应是一段固定的字节串，你可以清楚看到在你的代码与 h11r 之间传递的究竟是什么。

## 准备工作 {#before-you-start}

- CPython 3.11 或更高版本，以及一个终端。

## 安装 h11r {#install-h11r}

为这几篇教程新建一个目录，在其中安装 h11r。后面各页的脚本都放在这个目录里。

=== "uv"

    ```console
    uv init --bare h11r-tour
    cd h11r-tour
    uv add h11r
    ```

    教程中用 `python` 运行脚本；在 uv 项目里请换成 `uv run`，例如 `uv run first_client.py`。

=== "pip"

    ```console
    mkdir h11r-tour
    cd h11r-tour
    python -m venv .venv
    source .venv/bin/activate
    python -m pip install h11r
    ```

    在 Windows 上，用 `.venv\Scripts\activate` 激活虚拟环境。

wheel 覆盖 Linux（glibc 和 musl）、macOS 和 Windows，在这些平台上安装无需 Rust 工具链。

## 运行请求 {#run-the-request}

把下面的程序保存到 `h11r-tour` 中，命名为 `first_client.py`：

```python title="first_client.py"
--8<-- "examples/python/first_client.py"
```

运行：

```console
python first_client.py
```

输出如下：

```text
client would send:
GET /hello HTTP/1.1
Host: example.test

client received 200 with b'Hello from h11r!\n'
```

下面三节逐段讲解这个程序。其中的代码都摘自 `first_client.py`，无需再输入。

## 构造请求字节 {#build-the-request-bytes}

```python
--8<-- "examples/python/first_client.py:request"
```

一个 `Connection` 代表一条 HTTP/1.1 连接的一端；`Role.CLIENT` 让它成为发送请求、接收响应的那一端。

`send_request()` 接收方法、目标和标头字段，以字节形式返回请求的消息头。每个 HTTP/1.1 请求都带有 `Host` 字段（[RFC 9112 第 3.2 节](https://www.rfc-editor.org/rfc/rfc9112#section-3.2)）。`end_of_message()` 结束请求。这个请求没有主体，所以它不增加任何字节，但这次调用仍会让客户端进入等待响应的状态。

此时什么都还没有发出：真实的客户端会按调用返回的顺序，把这些字节写入套接字。

## 传入响应字节 {#pass-in-the-response-bytes}

```python
--8<-- "examples/python/first_client.py:response"
```

这里的响应是一段固定的字节串，由一个迭代器按需交出，代替套接字。状态行、标头字段和空行构成响应的消息头；`Content-Length: 17` 表示主体就是接下来的 17 个字节（[RFC 9112 第 6.3 节](https://www.rfc-editor.org/rfc/rfc9112#section-6.3)）。

## 读取事件 {#read-the-events}

```python
--8<-- "examples/python/first_client.py:events"
```

`next_event()` 每次返回一个事件，说明收到的字节意味着什么：`Response` 对应消息头，`Data` 对应主体的一段，`EndOfMessage` 表示响应已经完整。主体可能分成任意多个 `Data` 事件送达，所以程序一直收集，直到 `EndOfMessage`。事件支持按字段 `match`。

`h11r.NEED_DATA` 表示 h11r 手里没有完整的事件，这时程序才去读取传输层，并把读到的内容交给 `receive_data()`。客户端只在这一处读取。读到空字节串表示文件结束（EOF），此后 h11r 报告 `ConnectionClosed`；如果响应被截断，则报告错误。

## 回顾 {#recap}

- 每一端一个 `Connection`，按其 `Role` 创建。
- `send_request()` 和 `end_of_message()` 返回待写出的字节。
- 读到的字节交给 `receive_data()`，它们的含义由 `next_event()` 告诉你。只在 `NEED_DATA` 时再读取。

## 下一步 {#next-steps}

- [完成一次客户端与服务器的往返](round-trip.md)加入服务器一端和真实的字节流。
- [`Connection` 参考](../reference/connection.md)，以及本页用到的事件的[事件参考](../reference/events.md)。
