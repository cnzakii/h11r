# Simplified Chinese translation guide

This guide adds Simplified Chinese rules to the general process in
[the translation guide](README.md). The pages live in `docs/zh/`; the values
the Chinese site changes are in `zh.toml` beside this file.

Terms follow the RFCs first, then the Simplified Chinese editions of the Python
documentation ([glossary][py], [`socket`][py-socket], [`asyncio` transports][py-asyncio],
[`asyncio` streams][py-streams]) and MDN ([translation guide][mdn-guide],
[glossary][mdn-glossary]). Glossary rows without a source are this project's
own convention.

## Write natural Chinese

Translate the meaning, then phrase it the way a Chinese technical writer would.
Do not translate word for word. Accuracy still decides: never add or drop a
fact to make a sentence read better.

- Rebuild the sentence instead of keeping the English order. Put the topic
  first, use short clauses, and drop articles and pronouns that Chinese does
  not need (一个, 它, 其).
- Avoid calques such as 以……的形式到达, 对……进行……, 地道的 X, and 从这里开始
  used for "start with".
- Headings must read as native Chinese headings: a noun phrase or a short
  verb-object phrase. A bare adjective such as 快 for "Fast" is not a heading.

| English | Literal (avoid) | Natural |
|---|---|---|
| If you need to… / Start with | 如果你需要…… / 从这里开始 | 要做的事 / 入口 |
| `send_request()` returns the bytes to write | `send_request()` 返回将要被写入的字节 | `send_request()` 返回待写出的字节 |
| a body can arrive as any number of `Data` events | 主体可以以任意数量的 `Data` 事件的形式到达 | 主体可能分成任意多个 `Data` 事件送达 |
| The content is maintained in English | 本页内容以英文维护 | 本页只维护英文版 |
| Fast (heading) | 快 | 性能 |
| Python-native and typed (heading) | 地道的 Python，类型完整 | 符合 Python 习惯，类型完备 |

## Tiers

Each term belongs to one tier. The glossary marks the tier as 译, 注 or 留.

- **译 (translate)**: the Chinese term is established and has one meaning, for
  example 连接, 请求, 主体 or 事件. Write the Chinese only.
- **注 (gloss on first use)**: a Chinese term exists, but readers may not
  recognize it. The first use on each page is written as `中文（English）`,
  for example 尾部字段（trailer field）, and later uses are Chinese only.
  Count per page, because readers can land on any page. This is MDN's form,
  as in 应用程序接口（API）.
- **留 (keep English)**:
  - API identifiers, always in inline code. `Connection` stays `Connection`
    when it means the class, never 连接.
  - Field names, methods, status codes with their reason phrases, transfer
    codings and connection options, exactly as they appear on the wire:
    `Content-Length`, `Transfer-Encoding`, `Connection: close`, `GET`,
    `CONNECT`, `100 Continue`, `chunked`, `keep-alive`. Add a Chinese class
    word after a field name where the sentence needs one, as in
    `Content-Length` 字段.
  - Acronyms and proper names: HTTP/1.1, HTTP/1.0, TLS, TCP, RFC, GIL,
    WebSocket and library names. An acronym readers may not know is explained
    on its first use on a page as `English（中文说明）`, then written in
    English, as [ruanyf][ruanyf-text] recommends (英文处理, item 5). Common
    ones such as TLS, TCP and HTTP are not explained.
  - Terms whose Chinese rendering would mislead. The glossary gives the reason
    for each.

## Glossary

### HTTP/1.1

| English | 译法 | Tier | Reason |
|---|---|---|---|
| connection | 连接 | 译 | `Connection` stays code when it means the class |
| endpoint / side | 端点 / 一端 | 译 | RFC 9110 §3.3: the client or the server |
| peer | 对端 | 译 | [Python][py-ssl] |
| client / server | 客户端 / 服务器 | 译 | [MDN][mdn-messages]. Not 服务端 |
| message | 消息 | 译 | [MDN][mdn-messages] |
| request / response | 请求 / 响应 | 译 | [MDN][mdn-messages] |
| informational response | 信息响应 | 译 | [MDN][mdn-status]. 1xx |
| final response | 最终响应 | 译 | |
| exchange | 交换 | 译 | One request and its response |
| start line / request line / status line | 起始行 / 请求行 / 状态行 | 译 | [MDN][mdn-messages] for 起始行; RFC 9112 §3, §4 |
| request target | 请求目标 | 译 | RFC 9112 §3.2 |
| reason phrase | 原因短语 | 译 | RFC 9112 §4 |
| head (of a message) | 消息头 | 译 | The start line and the header section |
| header / header field | 标头 / 标头字段 | 译 | [MDN glossary][mdn-glossary]. Not 首部 or 头部 |
| field / field section / field line | 字段 / 字段节 / 字段行 | 译 | RFC 9110 §5, RFC 9112 §5 |
| body / chunk | 主体 / 分块 | 译 | [MDN][mdn-messages], [MDN][mdn-te] |
| trailer field / trailer section | 尾部字段 / 尾部字段节 | 注 | RFC 9110 §6.5. MDN's 挂载 is not used. `trailers` stays code |
| framing / message framing | 分帧 / 消息分帧 | 译 | How a recipient finds where a message ends, RFC 9112 §6 |
| transfer coding | 传输编码 | 译 | RFC 9112 §7. `Transfer-Encoding` stays code |
| chunked transfer coding | 分块传输编码 | 译 | [MDN][mdn-trailer]. The `chunked` coding stays code |
| chunk extension / chunk-size line | 分块扩展 / 分块长度行 | 译 | RFC 9112 §7.1 |
| persistent connection / keep-alive | 长连接 | 注 | [MDN][mdn-conn]: 长连接, also called a keep-alive connection. `keep_alive` and `Connection: keep-alive` stay code |
| connection reuse | 连接复用 | 译 | |
| cycle (one exchange on a connection) | 周期 | 译 | h11r's term |
| pipelining | 流水线 | 注 | [MDN][mdn-conn]: HTTP 流水线 |
| protocol upgrade / switch protocols | 协议升级 / 切换协议 | 译 | [MDN][mdn-upgrade]. The `Upgrade` field and `101 Switching Protocols` stay English |
| protocol handoff | 协议移交 | 译 | Handing the connection to the next protocol |
| tunnel | 隧道 | 译 | [MDN][mdn-connect]. `CONNECT` stays code |
| intermediary / proxy / hop-by-hop | 中介 / 代理 / 逐跳 | 译 | [MDN][mdn-conn] |
| request smuggling | 请求走私 | 注 | RFC 9112 §11.2 |
| lenient / strict parsing | 宽松解析 / 严格解析 | 译 | |
| inbound limit | 入站限制 | 译 | `max_head_bytes` and `max_header_count` stay code |
| truncated message | 不完整的消息 | 译 | RFC 9112 §8: incomplete message |
| passthrough write | 直通写入 | 译 | Writing the caller's own body object |
| zero-copy | 零拷贝 | 译 | |
| wait (a `next_event()` result that is not an event) | 等待 | 译 | `ReceiveStatus`, `NEED_DATA` and `NEED_RESPONSE` stay code |
| protocol error | 协议错误 | 译 | The exception classes stay code |

### Python and the binding

| English | 译法 | Tier | Reason |
|---|---|---|---|
| sans-I/O | sans-I/O | 留 | A design-pattern name. 无 I/O misleads: the caller still performs the I/O. Keep the English casing |
| event | 事件 | 译 | |
| event loop | 事件循环 | 译 | [Python][py-asyncio] |
| buffer / buffer protocol | 缓冲区 / 缓冲协议 | 译 | [Python][py] |
| bytes-like object | 字节型对象 | 译 | [Python][py] |
| free-threaded | 自由线程 | 注 | [Python][py]. A free-threaded build is 自由线程构建版 |
| GIL | 全局解释器锁（GIL） | 注 | [Python][py] |
| backpressure | 背压 | 注 | |
| high / low water mark | 高水位 / 低水位 | 译 | [Python][py-asyncio] |
| socket | 套接字 | 译 | [Python][py-socket] |
| asyncio streams | asyncio 流 API | 译 | [Python][py-streams] titles the page 流. Write 流 API, or name `StreamReader` and `StreamWriter` |
| transport | 传输层 / 传输 | 译 | [Python][py-asyncio] |
| end of file (EOF) | 文件结束（EOF） | 注 | |
| immutable | 不可变 | 译 | [Python][py] |
| type stub | 类型存根 | 译 | [Python][py-typing] |
| Rust core | Rust 内核 | 译 | |
| wheel | wheel | 留 | A packaging format name |

## Typography

These rules follow the [MDN translation guide][mdn-guide], then
[ruanyf][ruanyf] and [sparanoid][sparanoid]. Where they differ, MDN wins.

- **Spacing**: put one half-width space between Chinese and Latin letters,
  digits or inline code: 支持 CPython 3.11 至 3.15, 调用 `receive_data()` 时.
- **Punctuation**: Chinese sentences use full-width punctuation (，。：；？！（）“”),
  with no space next to it: 它是 HTTP/1.1。 and 文件结束（EOF）. Separate
  items in a list with 、, even when they are English: `Request`、`Data` 和 `EndOfMessage`.
  Use “” for quotes, not 「」. A sentence that is entirely English keeps
  half-width punctuation.
- **Numbers and units**: write digits half-width and put a space before a unit,
  as in 1 MiB, 30 秒 and 65,536 字节. Write percentages without a space: 15%.
  Keep KiB and KB exactly as the English has them. In prose, 4× becomes 4 倍;
  tables keep ×. Write ranges with ～ and the unit on both ends: 13 倍～39 倍
  ([ruanyf][ruanyf-number]).
- **Headings**: a heading never ends with 。，：； ([ruanyf][ruanyf-marks]).
- **Line breaks**: write each paragraph on one line. In Markdown, a line break
  between Chinese characters becomes a space ([MDN][mdn-guide]).
- **Links**: spacing depends on the neighbouring characters, not on the link
  markup: 请参阅[事件指南](...)；交给 [wsproto](...) 处理.
- **RFC citations**: write RFC 9112 第 9.3 节 and RFC 9112 附录 C, linked to the
  section. Do not use §: it is rare in Chinese prose, and ruanyf writes
  第 1.3 节.
- **Style**: address the reader as 你, not 您 ([MDN][mdn-guide]). Drop English
  plurals: 事件, not events. Prefer the active voice.

## Admonition titles

| Type | Title |
|---|---|
| `note` | 备注 |
| `tip` | 提示 |
| `info` | 说明 |
| `warning` | 警告 |
| `danger` | 危险 |
| `example` | 示例 |

The lag banner:

```markdown
!!! warning "翻译滞后"
    本页落后于[英文原文](/<path>/)，内容以英文为准。
```

[py]: https://docs.python.org/zh-cn/3/glossary.html
[py-socket]: https://docs.python.org/zh-cn/3/library/socket.html
[py-ssl]: https://docs.python.org/zh-cn/3/library/ssl.html
[py-asyncio]: https://docs.python.org/zh-cn/3/library/asyncio-protocol.html
[py-streams]: https://docs.python.org/zh-cn/3/library/asyncio-stream.html
[py-typing]: https://docs.python.org/zh-cn/3/library/typing.html
[mdn-guide]: https://github.com/mdn/translated-content/blob/main/docs/zh-cn/translation-guide.md
[mdn-glossary]: https://github.com/mdn/translated-content/blob/main/docs/zh-cn/glossary.md
[mdn-messages]: https://developer.mozilla.org/zh-CN/docs/Web/HTTP/Guides/Messages
[mdn-status]: https://developer.mozilla.org/zh-CN/docs/Web/HTTP/Reference/Status
[mdn-conn]: https://developer.mozilla.org/zh-CN/docs/Web/HTTP/Guides/Connection_management_in_HTTP_1.x
[mdn-te]: https://developer.mozilla.org/zh-CN/docs/Web/HTTP/Reference/Headers/Transfer-Encoding
[mdn-trailer]: https://developer.mozilla.org/zh-CN/docs/Web/HTTP/Reference/Headers/Trailer
[mdn-upgrade]: https://developer.mozilla.org/zh-CN/docs/Web/HTTP/Guides/Protocol_upgrade_mechanism
[mdn-connect]: https://developer.mozilla.org/zh-CN/docs/Web/HTTP/Reference/Methods/CONNECT
[ruanyf]: https://github.com/ruanyf/document-style-guide
[ruanyf-text]: https://github.com/ruanyf/document-style-guide/blob/master/docs/text.md
[ruanyf-marks]: https://github.com/ruanyf/document-style-guide/blob/master/docs/marks.md
[ruanyf-number]: https://github.com/ruanyf/document-style-guide/blob/master/docs/number.md
[sparanoid]: https://github.com/sparanoid/chinese-copywriting-guidelines
