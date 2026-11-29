---
title: 错误
description: h11r 抛出的异常及其含义。
source_commit: cd5b989
---

# 错误

方法拒绝一次调用，或者收到的字节违反了协议时，会抛出下列异常。每种异常发生后还有什么可用，见[错误、限制与宽松解析](../guides/errors-and-limits.md)。

::: h11r.ProtocolError
    options:
      members: false

::: h11r.LocalProtocolError
    options:
      members: false

::: h11r.RemoteProtocolError
    options:
      members: false
