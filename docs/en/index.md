---
title: Overview
description: A fast, typed Sans-I/O HTTP/1.1 library for Python, with a Rust core.
hide:
  - navigation
  - toc
---

<div class="nq-home" markdown>

<div class="nq-hero" markdown>
<div markdown>

<p class="nq-eyebrow">HTTP/1.1 · Python</p>

# HTTP/1.1 for Python, on the I/O you already have

<p class="nq-lede">
h11r turns received bytes into events and your calls into bytes to send. Your
code owns the transport, TLS and the event loop; a Rust core does the protocol
work.
</p>

<div class="nq-actions" markdown>
[Start the tutorial](learn/first-request.md){ .md-button .md-button--primary }
[API reference](reference/index.md){ .md-button }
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
  <title id="sansio-title">The Sans-I/O boundary</title>
  <desc id="sansio-desc">Your program passes the bytes it reads to h11r; h11r returns events, and bytes to write for each message you send.</desc>
  <rect class="box" x="2" y="8" width="178" height="198" rx="12"/>
  <text class="title" x="22" y="42">Your program</text>
  <text class="item" x="22" y="78">TCP socket</text>
  <text class="item" x="22" y="104">TLS</text>
  <text class="item" x="22" y="130">event loop</text>
  <text class="item" x="22" y="156">application logic</text>
  <rect class="core" x="340" y="8" width="178" height="198" rx="12"/>
  <text class="core-title" x="360" y="42">h11r</text>
  <text class="item" x="360" y="78">HTTP/1.1 framing</text>
  <text class="item" x="360" y="104">connection state</text>
  <text class="item" x="360" y="130">keep-alive</text>
  <text class="item" x="360" y="156">Rust core</text>
  <path class="flow" d="M188 86 H326"/>
  <path class="flow-head" d="M334 86 l-10 -5 v10 z"/>
  <text class="label" x="261" y="74" text-anchor="middle">bytes received</text>
  <path class="flow" d="M332 134 H194"/>
  <path class="flow-head" d="M186 134 l10 -5 v10 z"/>
  <text class="label" x="261" y="156" text-anchor="middle">bytes to send, events</text>
</svg>
<figcaption>h11r never opens a socket: you pass in the bytes you read, and write the bytes that come out.</figcaption>
</figure>

</div>

## Why h11r

<div class="nq-cards" markdown>
<div class="nq-card" markdown>
<span class="nq-stat">4–20×</span>

### Fast

HTTP/1.1 exchanges complete
[4–20× faster](https://github.com/cnzakii/h11r#performance) than with the
pure-Python [h11](https://h11.readthedocs.io/).
</div>
<div class="nq-card" markdown>
<span class="nq-stat">httparse · RFC 9112</span>

### Strict, on a proven parser

Messages are parsed by Rust's [httparse](https://github.com/seanmonstar/httparse),
the HTTP/1.x parser behind [hyper](https://github.com/hyperium/hyper), and
framed strictly as [RFC 9112](https://www.rfc-editor.org/rfc/rfc9112) specifies.
</div>
<div class="nq-card" markdown>
<span class="nq-stat">.pyi</span>

### Pythonic and typed

Immutable events with readable `repr()` and `match` support, Python
exceptions, and precise stubs for editors and type checkers.
</div>
<div class="nq-card" markdown>
<span class="nq-stat">sans-I/O</span>

### Fits any runtime

h11r never opens sockets or starts an event loop, so the same code runs on
asyncio, threads, Trio, or in-memory tests.
</div>
</div>

## Sister libraries

h11r has two siblings from the same author: Sans-I/O libraries for the later
HTTP versions, built the same way.

<!-- Each library publishes its logo at docs/overrides/assets/brand/<name>-logo.svg. -->
<div class="nq-family">
<a href="./" aria-current="page"><img src="assets/brand/h11r-logo.svg" alt=""><strong>h11r</strong><span>HTTP/1.1, Rust core</span></a>
<a href="https://ngh2.readthedocs.io/"><img src="https://raw.githubusercontent.com/cnzakii/ngh2/main/docs/overrides/assets/brand/ngh2-logo.svg" alt=""><strong>ngh2</strong><span>HTTP/2, on nghttp2</span></a>
<a href="https://ngquic.readthedocs.io/"><img src="https://raw.githubusercontent.com/cnzakii/ngquic/main/docs/overrides/assets/brand/ngquic-logo.svg" alt=""><strong>ngquic</strong><span>QUIC and HTTP/3, on ngtcp2</span></a>
</div>

</div>
