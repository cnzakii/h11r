---
title: 标头
description: 标头字段和尾部字段，以及发送方法接受的字段输入。
source_commit: cd5b989
---

# 标头

接受标头字段或尾部字段（trailer field）的方法，既接受 `Headers` 对象，也接受任何由 `(name, value)` 对组成的可迭代对象，其中每一项可以是 `str` 或字节型对象。字段的顺序和重复的字段都会保留。收到的消息头和尾部字段以 `Headers` 表示。

::: h11r.Headers
    options:
      members:
        - get
        - get_all
