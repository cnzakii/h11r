---
title: 直通写入
description: 发送文件区段之类的主体对象而不经 h11r 复制，并把数据接收到一个复用的缓冲区里。
source_commit: cd5b989
---

# 直通写入

`send_data()` 返回一个包含主体及其分帧的 `bytes` 对象，对大多数主体来说这是最简单的做法。如果主体是一个文件，或者是传输层应当原样写出的缓冲区，`send_data_parts()` 则只返回原始对象前后的分帧，由传输层自己写出这三部分。

## 运行示例 {#run-the-example}

把下面的程序保存为 `zero_copy_body.py`：

```python title="zero_copy_body.py"
--8<-- "examples/python/zero_copy_body.py"
```

运行：

```console
python zero_copy_body.py
```

输出如下：

```text
server received POST /upload
server received 55 exact file-region bytes
h11r added chunk framing b'37\r\n' ... b'\r\n'
client received upload response 204
upload exchange is complete and the connection is reusable
```

## 用大小描述主体 {#describe-the-body-by-its-size}

```python
--8<-- "examples/python/zero_copy_body.py:region"
```

`send_data_parts()` 接受缓冲区（其长度就是 `nbytes`），也接受任何带有整数 `nbytes` 属性、声明自己代表多少字节的对象。`FileRegion` 就是这样的对象：一个文件、一个偏移量和一个长度，h11r 从不读取它。

## 按顺序写出各部分 {#write-the-parts-in-order}

```python
--8<-- "examples/python/zero_copy_body.py:parts"
```

`send_data_parts()` 返回 `(prefix, original_object, suffix)`：主体之前的分帧、你传入的同一个对象，以及主体之后的分帧。使用分块传输编码时，前缀是十六进制的分块长度（`37` 即 55），后缀结束这个分块；使用 `Content-Length` 时，两者都为空。

依次写出前缀、恰好 `nbytes` 个字节的主体，然后是后缀。这里主体通过 [`socket.sendfile()`](https://docs.python.org/3/library/socket.html#socket.socket.sendfile) 发出，它在平台支持时使用 `os.sendfile()`。h11r 已经把主体计为已发送，所以如果某次部分写入无法续写，就要丢弃这个连接。

## 接收到复用的缓冲区 {#receive-into-a-reused-buffer}

```python
--8<-- "examples/python/zero_copy_body.py:recv_into"
```

`socket.recv()` 每次读取都会分配一个新的 `bytes` 对象。`socket.recv_into()` 则填充一个只分配一次的缓冲区，`receive_data()` 接受已填充部分的 `memoryview`。读到零字节时得到一个空切片，它和 `b""` 一样表示文件结束（EOF）。

## 下一步 {#next-steps}

- [协议移交](protocol-handoff.md)在 Upgrade 之后把连接交给另一个协议。
- [`send_data_parts()` 参考](../reference/connection.md#h11r.Connection.send_data_parts)。
