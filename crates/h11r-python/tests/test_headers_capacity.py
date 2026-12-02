from __future__ import annotations

import sys

import h11r
import pytest


class Claimed:
    """A header source whose `__len__` claims far more fields than it yields."""

    def __init__(self, length: int, items: list[object]) -> None:
        self.length = length
        self.items = items

    def __len__(self) -> int:
        return self.length

    def __iter__(self):
        return iter(self.items)


@pytest.mark.parametrize("length", [1 << 40, 1 << 58, sys.maxsize])
def test_a_huge_claimed_length_does_not_decide_the_allocation(length: int) -> None:
    with pytest.raises(TypeError, match="each header must be a 2-tuple"):
        h11r.Headers(Claimed(length, [b"not a pair"]))

    headers = h11r.Headers(Claimed(length, [(b"Host", b"x")]))

    assert list(headers) == [(b"Host", b"x")]
