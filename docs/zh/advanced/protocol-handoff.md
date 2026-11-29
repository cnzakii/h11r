---
title: 协议移交
description: 接受 HTTP/1.1 到 WebSocket 的 Upgrade，把连接连同已经到达的字节交给 wsproto。
source_commit: cd5b989
---

# 协议移交

Upgrade 或 CONNECT 成功之后，HTTP/1.1 在连接上的某个确切字节处结束，此后的一切都属于另一个协议。h11r 在这个字节处停下，并把它已经收到的、越过这一边界的字节交给你。本页把一条连接升级为 WebSocket，并交给 [wsproto](https://python-hyper.org/projects/wsproto/) 处理。

## 安装 wsproto {#install-wsproto}

示例用 wsproto 处理 WebSocket 一侧：

=== "uv"

    ```console
    uv add wsproto
    ```

=== "pip"

    ```console
    python -m pip install wsproto
    ```

## 运行升级 {#run-the-upgrade}

把下面的程序保存为 `websocket_upgrade.py`：

```python title="websocket_upgrade.py"
--8<-- "examples/python/websocket_upgrade.py"
```

运行：

```console
python websocket_upgrade.py
```

输出如下：

```text
server accepted Upgrade request for /chat
client received WebSocket text: 'welcome'
```

程序检查了握手所要求的 WebSocket 字段（[RFC 6455 第 4.2.1 节](https://www.rfc-editor.org/rfc/rfc6455#section-4.2.1)）。生产环境的服务器还要施加自己的来源和身份验证策略。

## 停在请求处 {#stop-at-the-request}

```python
--8<-- "examples/python/websocket_upgrade.py:boundary"
```

请求用 `Connection: Upgrade` 和一个 `Upgrade` 字段提出切换（[RFC 9110 第 7.8 节](https://www.rfc-editor.org/rfc/rfc9110#section-7.8)）。在它的 `EndOfMessage` 之后，服务器的 `next_event()` 返回 `PAUSED`：在服务器作答之前，h11r 无从知道接下来的字节是不是 HTTP。

## 接受切换 {#accept-the-switch}

```python
--8<-- "examples/python/websocket_upgrade.py:switch"
```

`101 Switching Protocols` 响应表示接受切换（[RFC 9110 第 15.2.2 节](https://www.rfc-editor.org/rfc/rfc9110#section-15.2.2)）。这条连接上的 HTTP 随该响应消息头末尾的空行一同结束。要拒绝切换，就改为发送一个最终响应，连接仍然是 HTTP。

## 把字节交出去 {#hand-the-bytes-on}

```python
--8<-- "examples/python/websocket_upgrade.py:handoff"
```

第一个 WebSocket 帧与 `101` 响应在同一次读取中到达。`trailing_data` 返回这些字节，以及传输层是否已到文件结束（EOF）；在再次读取传输层之前，先把它们交给下一个协议。从这里开始，每个字节都交给 wsproto，而不是 h11r。

CONNECT 成功的情况与此相同：收到 `2xx` 响应之后，连接就成了隧道（[RFC 9110 第 9.3.6 节](https://www.rfc-editor.org/rfc/rfc9110#section-9.3.6)），`trailing_data` 中是隧道里最先到达的字节。

## 下一步 {#next-steps}

- `trailing_data` 的说明见 [`Connection` 参考](../reference/connection.md)。
- `PAUSED` 出现的场合见[处理事件](../guides/events.md)。
