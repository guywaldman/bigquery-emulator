import base64
import binascii


def cpp_string_bytes_comparison(function, args, expected, typ, got, upstream_aliases):
    binary_repeat = function == "repeat" and args and args[0][0] == "BYTES"
    binary_padding = upstream_aliases and function in ("lpad_bytes", "rpad_bytes")
    if expected[0] != "STRING" or not (binary_repeat or binary_padding):
        return None
    if typ != "BYTES" or got is None or expected[1] is None:
        return False
    try:
        return base64.b64decode(got, validate=True) == expected[1].encode("utf-8")
    except (ValueError, TypeError, binascii.Error):
        return False
