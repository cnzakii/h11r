---
title: 概览
description: 快速、类型完备的 Sans-I/O HTTP/1.1 Python 库，内核用 Rust 实现。
source_commit: cd5b989
hide:
  - navigation
  - toc
---

<div class="nq-home" markdown>

<div class="nq-hero" markdown>
<div markdown>

<p class="nq-eyebrow">HTTP/1.1 · Python</p>

# 在你自己的 I/O 上运行 HTTP/1.1

<p class="nq-lede">
h11r 把收到的字节转换为事件，把你的调用转换为待发送的字节。传输层、TLS 和事件循环都由你的代码掌控，协议层的工作交给 Rust 内核。
</p>

<div class="nq-actions" markdown>
[开始教程](learn/first-request.md){ .md-button .md-button--primary }
[API 参考](reference/index.md){ .md-button }
</div>

<div class="nq-install" markdown>

=== "uv"

    ```console
    uv add h11r
    ```

=== "pip"

    ```console
    pip install h11r
    ```

</div>

</div>

<figure class="nq-figure">
<svg viewBox="0 0 520 214" role="img" aria-labelledby="sansio-title sansio-desc" xmlns="http://www.w3.org/2000/svg">
  <title id="sansio-title">Sans-I/O 的边界</title>
  <desc id="sansio-desc">你的程序把读到的字节交给 h11r；h11r 返回事件，并为你发送的每条消息返回待写出的字节。</desc>
  <rect class="box" x="2" y="8" width="178" height="198" rx="12"/>
  <text class="title" x="22" y="42">你的程序</text>
  <text class="item" x="22" y="78">TCP 套接字</text>
  <text class="item" x="22" y="104">TLS</text>
  <text class="item" x="22" y="130">事件循环</text>
  <text class="item" x="22" y="156">应用逻辑</text>
  <rect class="core" x="340" y="8" width="178" height="198" rx="12"/>
  <text class="core-title" x="360" y="42">h11r</text>
  <text class="item" x="360" y="78">HTTP/1.1 分帧</text>
  <text class="item" x="360" y="104">连接状态</text>
  <text class="item" x="360" y="130">长连接</text>
  <text class="item" x="360" y="156">Rust 内核</text>
  <path class="flow" d="M188 86 H326"/>
  <path class="flow-head" d="M334 86 l-10 -5 v10 z"/>
  <text class="label" x="261" y="74" text-anchor="middle">收到的字节</text>
  <path class="flow" d="M332 134 H194"/>
  <path class="flow-head" d="M186 134 l10 -5 v10 z"/>
  <text class="label" x="261" y="156" text-anchor="middle">待发送的字节 + 事件</text>
</svg>
<figcaption>h11r 从不打开套接字：读到的字节由你传入，产出的字节也由你写出。</figcaption>
</figure>

</div>

## 为什么选择 h11r {#why-h11r}

<div class="nq-cards" markdown>
<div class="nq-card" markdown>
<span class="nq-stat">4–20×</span>

### 高性能 {#fast}

完成 HTTP/1.1 交换的速度是纯 Python 实现 [h11](https://h11.readthedocs.io/) 的 [4 倍～20 倍](https://github.com/cnzakii/h11r#performance)。
</div>
<div class="nq-card" markdown>
<span class="nq-stat">httparse · RFC 9112</span>

### 成熟的解析器，严格遵循规范 {#strict-on-a-proven-parser}

消息由 Rust 的 [httparse](https://github.com/seanmonstar/httparse) 解析，[hyper](https://github.com/hyperium/hyper) 用的也是它；消息边界严格按 [RFC 9112](https://www.rfc-editor.org/rfc/rfc9112) 的规定划分。
</div>
<div class="nq-card" markdown>
<span class="nq-stat">.pyi</span>

### 符合 Python 习惯，类型完备 {#pythonic-and-typed}

事件是不可变对象，`repr()` 清晰易读，并支持 `match`；错误以 Python 异常的形式抛出；附带精确的类型存根，编辑器和类型检查器开箱即用。
</div>
<div class="nq-card" markdown>
<span class="nq-stat">sans-I/O</span>

### 不绑定运行时 {#fits-any-runtime}

h11r 不打开套接字，也不启动事件循环，同一份代码可以用在 asyncio、多线程、Trio 或内存中的测试里。
</div>
</div>

## 姊妹项目 {#sister-libraries}

h11r 还有两个出自同一作者的姊妹库，都是面向更新 HTTP 版本的 Sans-I/O 库，设计思路一致。

<!-- Each library publishes its logo at docs/overrides/assets/brand/<name>-logo.svg. -->
<div class="nq-family">
<a href="./" aria-current="page"><img src="assets/brand/h11r-logo.svg" alt=""><strong>h11r</strong><span>HTTP/1.1，Rust 内核</span></a>
<a href="https://ngh2.readthedocs.io/zh/"><img src="https://raw.githubusercontent.com/cnzakii/ngh2/main/docs/overrides/assets/brand/ngh2-logo.svg" alt=""><strong>ngh2</strong><span>HTTP/2，基于 nghttp2</span></a>
<a href="https://ngquic.readthedocs.io/zh/"><img src="https://raw.githubusercontent.com/cnzakii/ngquic/main/docs/overrides/assets/brand/ngquic-logo.svg" alt=""><strong>ngquic</strong><span>QUIC 与 HTTP/3，基于 ngtcp2</span></a>
</div>

</div>
