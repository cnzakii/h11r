"""Show what the stub's private type aliases stand for in signatures."""

import re

import griffe


def _type_aliases(module: griffe.Module) -> dict[str, str]:
    """Return each private ``TypeAlias`` of the stub with its value expanded."""
    aliases = {
        name: str(member.value)
        for name, member in module.members.items()
        if name.startswith("_")
        and not member.is_alias
        and member.is_attribute
        and str(member.annotation) == "TypeAlias"
    }
    for name, value in aliases.items():
        aliases[name] = _display_annotation(value, aliases)
    return aliases


def _display_annotation(
    annotation: str | griffe.Expr | None, aliases: dict[str, str]
) -> str | None:
    if annotation is None:
        return None
    value = str(annotation)
    for name, replacement in aliases.items():
        value = re.sub(rf"\b{re.escape(name)}\b", replacement, value)
    return value


def _expand_private_aliases(obj: griffe.Object, aliases: dict[str, str]) -> None:
    if obj.is_function:
        for function in [obj, *(obj.overloads or ())]:
            for parameter in function.parameters:
                parameter.annotation = _display_annotation(
                    parameter.annotation, aliases
                )
            function.returns = _display_annotation(function.returns, aliases)
    elif obj.is_attribute:
        obj.annotation = _display_annotation(obj.annotation, aliases)


class PrivateAliases(griffe.Extension):
    """Replace private type aliases, which the reference hides, by their value."""

    def on_package(self, *, pkg: griffe.Module, **kwargs: object) -> None:
        if pkg.path != "h11r":
            return

        aliases = _type_aliases(pkg["_core"])
        for name in pkg.exports or ():
            alias = pkg.members.get(name)
            if alias is None or not alias.is_alias or not alias.target.is_class:
                continue
            for member in alias.target.members.values():
                _expand_private_aliases(member, aliases)


if __name__ == "__main__":
    from griffe_stub_overloads import StubOverloads

    package = griffe.load(
        "h11r",
        search_paths=["crates/h11r-python/python"],
        allow_inspection=False,
        extensions=griffe.Extensions(StubOverloads(), PrivateAliases()),
        docstring_parser="google",
    )
    connection = package.members["Connection"].target
    send_request = connection.members["send_request"]
    send_data_parts = connection.members["send_data_parts"]
    headers_get = package.members["Headers"].target.members["get"]

    assert "_Buffer" not in str(send_request.signature())
    assert "Headers | Iterable[tuple[bytes | bytearray | memoryview | str" in str(
        send_request.signature()
    )
    assert str(send_data_parts.signature()).count("_DataT") == 2
    assert headers_get.docstring.value.startswith("Return the first value")
    assert len(headers_get.overloads) == 2
    assert "_Buffer" not in str(headers_get.overloads[0].signature())
