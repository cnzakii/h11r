---
title: Passthrough writes
description: Send a body object such as a file region without copying it through h11r, and receive into a reused buffer.
---

# Passthrough writes

`send_data()` returns one `bytes` object with the body and its framing, which
is the simplest choice for most bodies. When the body is a file, or a buffer
your transport should write as it is, `send_data_parts()` returns the framing
around the original object instead, and the transport writes the three parts
itself.

## Run the example

Save this program as `zero_copy_body.py`:

```python title="zero_copy_body.py"
--8<-- "examples/python/zero_copy_body.py"
```

Run it:

```console
python zero_copy_body.py
```

It prints:

```text
server received POST /upload
server received 55 exact file-region bytes
h11r added chunk framing b'37\r\n' ... b'\r\n'
client received upload response 204
upload exchange is complete and the connection is reusable
```

## Describe the body by its size

```python
--8<-- "examples/python/zero_copy_body.py:region"
```

`send_data_parts()` accepts a buffer, whose length is its `nbytes`, or any
object with an integer `nbytes` property that states how many bytes it stands
for. `FileRegion` is such an object: a file, an offset and a length, which
h11r never reads.

## Write the parts in order

```python
--8<-- "examples/python/zero_copy_body.py:parts"
```

`send_data_parts()` returns `(prefix, original_object, suffix)`: the framing
before the body, the same object you passed in, and the framing after it.
With chunked transfer coding, the prefix is the chunk length in hexadecimal
(`37` is 55) and the suffix ends the chunk; with `Content-Length`, both are
empty.

Write the prefix, exactly `nbytes` bytes of the body, then the suffix. Here
the body goes out with
[`socket.sendfile()`](https://docs.python.org/3/library/socket.html#socket.socket.sendfile),
which uses `os.sendfile()` where the platform has it. h11r has already counted
the body as sent, so if a partial write cannot be resumed, discard the
connection.

## Receive into a reused buffer

```python
--8<-- "examples/python/zero_copy_body.py:recv_into"
```

`socket.recv()` allocates a new `bytes` object for every read.
`socket.recv_into()` fills a buffer you allocate once, and `receive_data()`
takes a `memoryview` of the filled part. A read of zero bytes gives an empty
slice, which marks end of file just as `b""` does.

## Next steps

- [Protocol handoff](protocol-handoff.md) hands a connection to another
  protocol after Upgrade.
- The [`send_data_parts()` reference](../reference/connection.md#h11r.Connection.send_data_parts).
