---
title: Headers
description: Header and trailer fields, and the field input that send methods accept.
---

# Headers

Methods that take header or trailer fields accept a `Headers` object or any
iterable of `(name, value)` pairs, each a `str` or a bytes-like object. Field
order and repeated fields are kept. Received heads and trailers carry
`Headers`.

::: h11r.Headers
    options:
      members:
        - get
        - get_all
