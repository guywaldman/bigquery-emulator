"""Conservative parser for the scalar, array and struct compliance result syntax."""

import ast
import base64
import datetime
import json
import math
import re
import struct
import uuid
from dataclasses import dataclass
from decimal import Decimal, InvalidOperation


@dataclass(frozen=True)
class Type:
    kind: str
    children: tuple = ()
    name: str | None = None


@dataclass(frozen=True)
class Sequence:
    values: tuple
    unordered: bool = False
    element_type: Type | None = None


@dataclass(frozen=True)
class NullArray:
    element_type: Type


@dataclass(frozen=True)
class VerifiedNullArray(NullArray):
    pass


@dataclass(frozen=True)
class VisibleNullArray(NullArray):
    pass


@dataclass(frozen=True)
class RangeValue:
    start: str | None
    end: str | None


@dataclass(frozen=True)
class IntervalValue:
    months: int
    days: int
    nanoseconds: int


def parse_interval(text):
    match = re.fullmatch(
        r"([+-]?)(\d+)-(\d+)\s+([+-]?\d+)\s+([+-]?)(\d+):(\d+):(\d+)(?:\.(\d{1,9}))?",
        text,
    )
    if not match:
        raise Unsupported("interval representation")
    year_sign, years, months, days, time_sign, hours, minutes, seconds, fraction = match.groups()
    if int(months) >= 12 or int(minutes) >= 60 or int(seconds) >= 60:
        raise Unsupported("interval representation")
    total_months = (int(years) * 12 + int(months)) * (-1 if year_sign == "-" else 1)
    nanos = ((int(hours) * 60 + int(minutes)) * 60 + int(seconds)) * 1_000_000_000
    nanos += int((fraction or "").ljust(9, "0"))
    return IntervalValue(total_months, int(days), nanos * (-1 if time_sign == "-" else 1))


@dataclass(frozen=True)
class JsonValue:
    value: object


@dataclass(frozen=True)
class MapValue:
    entries: tuple


class Unsupported(ValueError):
    pass


def _map_literal(text):
    text = text.strip()
    cast = re.fullmatch(r"(?is)CAST\s*\(\s*(.*?)\s+AS\s+(STRING|FLOAT|FLOAT64|DOUBLE|INT64|INT32|UINT64|UINT32)\s*\)", text)
    if cast:
        value = _map_literal(cast[1])
        if value == ("null",):
            return value
        target = cast[2].upper()
        if target in ("FLOAT", "FLOAT64", "DOUBLE") and value[0] == "string" and value[1].lower() in ("nan", "inf", "-inf"):
            return ("float", value[1].lower())
        if target == "STRING" and value[0] == "string":
            return value
        if value[0] == "number":
            number = value[1]
            if target in ("INT64", "INT32", "UINT64", "UINT32"):
                bounds = {"INT64": (-2**63, 2**63 - 1), "INT32": (-2**31, 2**31 - 1), "UINT64": (0, 2**64 - 1), "UINT32": (0, 2**32 - 1)}
                low, high = bounds[target]
                if number == number.to_integral_value() and low <= number <= high:
                    return value
            if target in ("FLOAT", "FLOAT64", "DOUBLE"):
                converted = float(number)
                if target == "FLOAT":
                    converted = struct.unpack("f", struct.pack("f", converted))[0]
                if Decimal.from_float(converted) == number:
                    return value
        raise Unsupported("map key cast")
    if text.upper() == "NULL":
        return ("null",)
    if re.fullmatch(r"(?i)nan|inf|-inf", text):
        return ("float", text.lower())
    if re.fullmatch(r"[-+]?\d+(?:\.\d+)?", text):
        return ("number", Decimal(text))
    if len(text) >= 2 and text[0] in "\"'" and text[-1] == text[0] and "\\" not in text:
        value = text[1:-1].replace(text[0] * 2, text[0])
        if text[0] in value:
            raise Unsupported("SQL quote")
        return ("string", value)
    if text.startswith("[") and text.endswith("]"):
        inner = text[1:-1].strip()
        return ("array", tuple(_map_literal(x) for x in split_items(inner)) if inner else ())
    raise Unsupported("nonliteral map key")


def _map_key(text):
    text = text.strip()
    if text.startswith("ARRAY<STRING>"):
        return _map_literal(text[len("ARRAY<STRING>"):])
    return _map_literal(text)


def _map_call(text, function):
    match = re.fullmatch(r"(?is)" + function + r"\s*\((.*)\)", text.strip())
    if not match:
        raise Unsupported("map call")
    return split_items(match[1])


def _map_array_keys(text):
    args = _map_call(text, "MAP_FROM_ARRAY")
    if len(args) != 1 or not args[0].startswith("[") or not args[0].endswith("]"):
        raise Unsupported("map source")
    inner = args[0][1:-1].strip()
    if not inner:
        return []
    keys = []
    for item in split_items(inner):
        if not item.startswith("(") or not item.endswith(")"):
            raise Unsupported("map pair")
        pair = split_items(item[1:-1])
        if len(pair) != 2:
            raise Unsupported("map pair")
        _map_literal(pair[1])
        keys.append(_map_literal(pair[0]))
    return keys


def _unique_duplicate(keys):
    seen, duplicates = set(), set()
    for key in keys:
        if key in seen:
            duplicates.add(key)
        seen.add(key)
    if len(duplicates) != 1:
        raise Unsupported("ambiguous map key")
    return next(iter(duplicates))


def _compatible_map_keys(keys):
    if any(key[0] == "number" and (abs(key[1]) > 2**53 or Decimal.from_float(float(key[1])) != key[1]) for key in keys):
        return False
    kinds = {key[0] for key in keys if key[0] != "null"}
    if len(kinds) <= 1:
        return True
    if kinds != {"number", "float"}:
        return False
    return all(key[0] != "number" or Decimal.from_float(float(key[1])) == key[1] for key in keys)


def _verified_map_error(expected, message, sql):
    reasons = {
        "Duplicate map key": "Duplicate map keys are not allowed, but got multiple instances of key: ",
        "Duplicate map key argument": "Key provided more than once as argument: ",
        "Map key already exists": "Key already exists in map: ",
        "Map key does not exist": "Key does not exist in map: ",
        "Map key not found": "Key not found in map: ",
    }
    prefix = reasons.get(message)
    marker = "ERROR: generic::out_of_range: " + (prefix or "")
    if not prefix or not expected.strip().startswith(marker):
        return False
    try:
        wanted = _map_key(expected.strip()[len(marker):])
        match = re.fullmatch(r"(?is)\s*SELECT\s+(.+?)\s*;?\s*", sql)
        if not match or re.search(r"--|/\*|#|\bERROR\s*\(", sql, re.I):
            return False
        expr = match[1].strip().removesuffix(";").strip()
        if message == "Duplicate map key":
            keys = _map_array_keys(expr)
            if not _compatible_map_keys(keys):
                return False
            actual = _unique_duplicate(keys)
        elif message == "Map key not found":
            subscript = re.fullmatch(r"(?is)(MAP_FROM_ARRAY\s*\(.*\))\s*\[\s*KEY\s*\((.*)\)\s*\]", expr)
            if not subscript:
                return False
            keys, actual = _map_array_keys(subscript[1]), _map_literal(subscript[2])
            if not _compatible_map_keys(keys + [actual]) or actual in keys:
                return False
        else:
            call = re.fullmatch(r"(?is)(MAP_INSERT_OR_REPLACE|MAP_INSERT|MAP_REPLACE)\s*\((.*)\)", expr)
            if not call:
                return False
            function = call[1].upper()
            args = split_items(call[2])
            source = _map_array_keys(args[0])
            tail = args[1:]
            if function == "MAP_REPLACE" and tail and "->" in tail[-1]:
                if not re.fullmatch(r"(?is)\s*[A-Z_][A-Z_0-9]*\s*->\s*[A-Z_0-9+*/%().\s-]+", tail[-1]) or re.search(r"[A-Z_][A-Z_0-9]*\s*\(", tail[-1], re.I):
                    return False
                keys = [_map_literal(x) for x in tail[:-1]]
            else:
                if len(tail) % 2:
                    return False
                keys = [_map_literal(tail[i]) for i in range(0, len(tail), 2)]
                for i in range(1, len(tail), 2):
                    _map_literal(tail[i])
            if not _compatible_map_keys(source + keys):
                return False
            if message == "Duplicate map key argument":
                actual = _unique_duplicate(keys)
            else:
                if len(set(keys)) != len(keys):
                    return False
                if message == "Map key already exists" and function == "MAP_INSERT":
                    matching = set(keys) & set(source)
                elif message == "Map key does not exist" and function == "MAP_REPLACE":
                    matching = set(keys) - set(source)
                else:
                    return False
                if len(matching) != 1:
                    return False
                actual = next(iter(matching))
        return actual == wanted
    except (Unsupported, InvalidOperation, ValueError, IndexError, OverflowError):
        return False


def verified_error(expected, status, response, sql=""):
    error = response.get("error", {})
    if (
        status != 400
        or "\nERROR:" in expected
        or "\n[" in expected
        or not any(item.get("reason") == "invalidQuery" for item in error.get("errors", []))
    ):
        return False
    message = error.get("message", "")
    function_errors = {
        **{f"The offset to the function {name} must not be {reason}": name
           for name in ("LAG", "LEAD") for reason in ("null", "negative")},
        **{f"The N value for the NthValue function must {reason}": "NTH_VALUE"
           for reason in ("not be NULL", "be positive")},
        **{f"The N value (number of buckets) for the NTILE function must {reason}": "NTILE"
           for reason in ("not be NULL", "be positive")},
        **{f"The second argument to {name} function {reason}": name
           for name in ("APPROX_TOP_COUNT", "APPROX_TOP_SUM")
           for reason in ("must not be NULL", "must be positive", "cannot be greater than 100000")},
    }
    if message in function_errors and expected.strip() == "ERROR: generic::out_of_range: " + message:
        tokens = re.findall(
            r'''(?:--|#)[^\n]*|/\*.*?\*/|'(?:\\.|''|[^'])*'|"(?:\\.|""|[^"])*"|`(?:\\.|``|[^`])*`|[A-Za-z_][A-Za-z_0-9]*|[^\s]''',
            sql, re.S,
        )
        tokens = [t for t in tokens if not t.startswith(("--", "#", "/*"))]
        calls = {tokens[i].upper() for i in range(len(tokens) - 1) if tokens[i + 1] == "("}
        return function_errors[message] in calls and "ERROR" not in calls
    align_errors = {
        "Timestamp values must be unique within a partition",
        "Timestamp value in a time-series cannot be NULL",
        "ALIGN PERIOD evaluated to NULL",
        "ALIGN PERIOD must be positive",
        "ALIGN PERIOD multiplier must be positive",
    }
    align_expected = re.fullmatch(r"ERROR:\s*generic::out_of_range:\s*(.*?)\s*", expected)
    if align_expected and align_expected[1] in align_errors and message == align_expected[1]:
        tokens = re.findall(
            r'''(?:--|#)[^\n]*|/\*.*?\*/|'(?:\\.|''|[^'])*'|"(?:\\.|""|[^"])*"|`(?:\\.|``|[^`])*`|[A-Za-z_][A-Za-z_0-9]*|[^\s]''',
            sql,
            re.S,
        )
        tokens = [token for token in tokens if not token.startswith(("--", "#", "/*"))]
        if any(token.upper() == "ERROR" and i + 1 < len(tokens) and tokens[i + 1] == "(" for i, token in enumerate(tokens)):
            return False
        return any(
            tokens[i].upper() == "ALIGN" and tokens[i + 1] == "("
            and tokens[i - 1].upper() not in {"SELECT", "FROM", "AS"}
            and (tokens[i - 1] == ")" or re.fullmatch(r"[A-Za-z_][A-Za-z_0-9]*|`[^`]+`", tokens[i - 1]))
            for i in range(1, len(tokens) - 1)
        )
    if _verified_map_error(expected, message, sql):
        return True
    user_error = re.fullmatch(r"ERROR:\s*generic::out_of_range:\s*(.*?)\s*", expected)
    if user_error and message == user_error[1] and re.fullmatch(r"[A-Za-z0-9_ ]+", message):
        tokens = re.findall(
            r'''(?:--|#)[^\n]*|/\*.*?\*/|'(?:\\.|''|[^'])*'|"(?:\\.|""|[^"])*"|`(?:\\.|``|[^`])*`|[A-Za-z_][A-Za-z_0-9]*|[^\s]''',
            sql,
            re.S,
        )
        tokens = [t for t in tokens if not t.startswith(("--", "#", "/*"))]
        for i in range(len(tokens) - 3):
            if (tokens[i].upper() == "ERROR" and (i == 0 or tokens[i - 1] != ".")
                and tokens[i + 1] == "(" and tokens[i + 3] == ")"
                and tokens[i + 2] in (f"'{message}'", f'"{message}"')):
                return True
    assertion = re.fullmatch(
        r"ERROR:\s*generic::out_of_range:\s*(ASSERT_ROWS_MODIFIED (?:expected -?\d+ rows modified, but found \d+|must have a non-NULL argument))\s*",
        expected,
    )
    if assertion:
        return message == assertion[1] or (
            assertion[1] == "ASSERT_ROWS_MODIFIED must have a non-NULL argument"
            and message == "ASSERT_ROWS_MODIFIED must be non-NULL"
        )
    nested_assertion = re.fullmatch(
        r"ERROR:\s*generic::out_of_range:\s*(ASSERT_ROWS_MODIFIED expected -?\d+ array elements modified, but found \d+)\s*",
        expected,
    )
    if nested_assertion:
        return message == nested_assertion[1]
    assertion_payload = re.fullmatch(r"ERROR:\s*generic::out_of_range:\s*Assert failed: (.+)", expected)
    if assertion_payload:
        return message == "Assertion failed: " + assertion_payload[1]
    interval_range = re.fullmatch(
        r"ERROR:\s*generic::out_of_range:\s*Interval field (months|days|microseconds) '(-?\d+)' is out of range (-?\d+) to (\d+)\s*",
        expected,
    )
    if interval_range:
        field, raw, low, high = interval_range.groups()
        limit = {"months": 120_000, "days": 3_660_000, "microseconds": 316_224_000_000_000_000}[field]
        value = int(raw)
        return int(low) == -limit and int(high) == limit and not -limit <= value <= limit and message == f"Interval field {field} '{value}' is out of range -{limit} to {limit}"
    frame = re.fullmatch(
        r"ERROR:\s*generic::out_of_range:\s*Window frame offset for PRECEDING or FOLLOWING must be non-negative, but was (-[0-9]+(?:\.[0-9]+)?)\s*",
        expected,
    )
    if frame:
        actual = re.fullmatch(r"Window frame offset for PRECEDING or FOLLOWING must be non-negative, but was (-[0-9]+(?:\.[0-9]+)?)", message)
        return bool(actual and Decimal(actual[1]) == Decimal(frame[1]))
    if re.fullmatch(r"ERROR:\s*generic::out_of_range:\s*The boundary offset value cannot be null\s*", expected):
        return message == "The boundary offset value cannot be null"
    json_update = re.fullmatch(
        r"ERROR:\s*generic::out_of_range:\s*(Cannot SET (?:field of non-object|array offset of non-array) JSON value)\.?\s*",
        expected,
    )
    if json_update:
        return message == json_update[1]
    json_offset = re.fullmatch(
        r"ERROR:\s*generic::out_of_range:\s*(Cannot SET (?:a NULL offset of JSON|negative offset of JSON array: -\d+))\s*",
        expected,
    )
    if json_offset:
        return message == json_offset[1]
    if re.fullmatch(r"ERROR:\s*generic::out_of_range:\s*Struct element in MAP_FROM_ARRAY must not be NULL\s*", expected):
        return message == "MAP_FROM_ARRAY element is NULL"
    window_errors = {
        "Window size cannot be null.": "Window size cannot be null",
        "Window size cannot be zero.": "Window size cannot be zero",
        "Window size cannot be negative.": "Window size cannot be negative",
        "Window size cannot contain MONTH or YEAR parts.": "Window size cannot contain months",
        "Step size cannot be null.": "Step size cannot be null",
        "Step size cannot be zero.": "Step size cannot be zero",
        "Step size cannot be negative.": "Step size cannot be negative",
        "Step size cannot contain MONTH or YEAR parts.": "Step size cannot contain months",
        "Origin cannot be null.": "Origin cannot be null",
        "Window size must be greater than or equal to step size.": "Window size must be at least step size",
    }
    expected_window = re.fullmatch(r"ERROR:\s*generic::out_of_range:\s*(.*?)\s*", expected)
    if expected_window and expected_window[1] in window_errors:
        return message == window_errors[expected_window[1]]
    vector_errors = {
        "The input ARRAY to ENCODE_VECTOR must not be empty": "Vector input cannot be empty",
        "NULL values are not permitted in ENCODE_VECTOR": "Vector input cannot contain NULL",
        "NaN, +inf, or -inf values are not permitted in ENCODE_VECTOR": "Vector input must be finite",
    }
    if expected_window and expected_window[1] in vector_errors:
        return message == vector_errors[expected_window[1]]
    vector_dimensions = re.fullmatch(
        r"ERROR:\s*generic::out_of_range:\s*((?:Input ARRAY does not have a matching array_length \(\d+\) with the dims \(-?\d+\)|VECTOR\(\d+\) has dims \d+ but got a vector with dims \d+))\s*",
        expected,
    )
    if vector_dimensions:
        return message == vector_dimensions[1]
    if re.fullmatch(r"ERROR:\s*generic::out_of_range:\s*int64 overflow\s*", expected, re.I):
        match = re.fullmatch(r"INT64 cast out of range: ([+-]?\d+)", message)
        if match:
            value = int(match[1])
            return value < -(1 << 63) or value > (1 << 63) - 1
        return False
    if re.fullmatch(r"ERROR:\s*generic::out_of_range:\s*uint64 overflow\s*", expected, re.I):
        match = re.fullmatch(r"UINT64 sum overflow: (\d+)", message)
        if match:
            value = int(match[1])
            return value > (1 << 64) - 1
        match = re.fullmatch(r"UINT64 cast out of range: ([+-]?\d+)", message)
        if match:
            return int(match[1]) >= (1 << 64)
        return False
    empty_array = re.fullmatch(
        r"ERROR:\s*generic::out_of_range:\s*(ARRAY_FIRST cannot get the first element of an empty array|ARRAY_LAST cannot get the last element of an empty array)\s*",
        expected,
    )
    if empty_array:
        return message == empty_array[1]
    if re.fullmatch(r"ERROR:\s*generic::out_of_range:\s*Invalid empty time zone\s*", expected):
        return message == "Invalid empty time zone"
    if re.fullmatch(
        r"ERROR:\s*generic::out_of_range:\s*UPDATE with join requires that each row of the table being updated correspond with at most one joined row that matches the WHERE clause\s*",
        expected,
    ):
        return message == "UPDATE/MERGE must match at most one source row for each target row"
    if re.fullmatch(
        r"ERROR:\s*generic::out_of_range:\s*Multiple updates to overlapping paths are not allowed\.\s*",
        expected,
    ):
        return message == "Overlapping update targets"
    nested_null = re.fullmatch(
        r"ERROR:\s*generic::out_of_range:\s*Cannot execute a nested (DELETE|UPDATE|INSERT) statement on a NULL array value\s*",
        expected,
    )
    if nested_null:
        return message == f"Cannot execute nested {nested_null[1]} on NULL array"
    if re.fullmatch(
        r"ERROR:\s*generic::out_of_range:\s*Unnested arrays under STRICT mode must have equal lengths\s*",
        expected,
        re.I,
    ):
        return message == "Unnested arrays under STRICT mode must have equal lengths"
    if re.fullmatch(
        r"ERROR:\s*generic::out_of_range:\s*Illegal NULL separator in STRING_AGG\s*",
        expected,
        re.I,
    ):
        return message == "Illegal NULL separator in STRING_AGG"
    if re.fullmatch(
        r"ERROR:\s*generic::out_of_range:\s*The provided JSON input is not an integer\s*",
        expected,
        re.I,
    ):
        return message == "JSON input is not an integer"
    if re.fullmatch(r"ERROR:\s*generic::out_of_range:\s*Sequence step cannot be 0\.\s*", expected):
        return message == "Sequence step cannot be 0"
    json_int_error = re.fullmatch(
        r"ERROR:\s*generic::out_of_range:\s*The provided JSON number:\s*([^\s]+)\s+cannot be converted to an? (int32|int64|uint32|uint64)\s*",
        expected,
        re.I,
    )
    if json_int_error:
        try:
            number = Decimal(json_int_error[1])
            kind = json_int_error[2].upper()
            bounds = {"INT32": (-(1 << 31), (1 << 31) - 1), "INT64": (-(1 << 63), (1 << 63) - 1), "UINT32": (0, (1 << 32) - 1), "UINT64": (0, (1 << 64) - 1)}
            if not number.is_finite():
                return False
            if number != number.to_integral_value() and not float(number).is_integer():
                return message == "JSON number has a fractional part"
            low, high = bounds[kind]
            if number < low or number > high:
                return message == f"JSON number is out of {kind} range"
        except (InvalidOperation, ValueError, OverflowError):
            pass
        return False
    json_float_error = re.fullmatch(
        r"ERROR:\s*generic::out_of_range:\s*JSON number:\s*([^\s]+)\s+cannot be converted to FLOAT( without loss of precision)?\s*",
        expected,
        re.I,
    )
    if json_float_error:
        try:
            number = Decimal(json_float_error[1])
            if not number.is_finite():
                return False
            if json_float_error[2]:
                rounded = struct.unpack("!f", struct.pack("!f", float(number)))[0]
                return Decimal.from_float(rounded) != number and message == "JSON number loses FLOAT precision"
            return abs(number) > Decimal("3.4028234663852886e38") and message == "JSON number is out of FLOAT range"
        except (InvalidOperation, OverflowError, ValueError):
            return False
    json_double_error = re.fullmatch(
        r"ERROR:\s*generic::out_of_range:\s*JSON number:\s*([^\s]+)\s+cannot be converted to DOUBLE without loss of precision\s*",
        expected,
        re.I,
    )
    if json_double_error and message == "JSON number cannot be converted to FLOAT64":
        literal = re.fullmatch(
            r"\s*SELECT\s+(?:DOUBLE|FLOAT64|DOUBLE_ARRAY)\s*\(\s*JSON\s*(['\"])(\[?)([+-]?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?)(\]?)\1\s*,\s*wide_number_mode\s*=>\s*(['\"])exact\5\s*\)\s*;?\s*",
            sql,
            re.I,
        )
        if not literal or bool(literal[2]) != bool(literal[4]):
            return False
        try:
            number = Decimal(json_double_error[1])
            rounded = float(number)
            return number == Decimal(literal[3]) and math.isfinite(rounded) and Decimal.from_float(rounded) != number
        except (InvalidOperation, OverflowError, ValueError):
            return False
    if re.fullmatch(r"ERROR:\s*generic::out_of_range:\s*(?:Invalid cast of bytes to UTF8 string|A string is not valid UTF-8\.)\s*", expected):
        return message == "Invalid UTF-8 bytes"
    if re.fullmatch(r"ERROR:\s*generic::out_of_range:\s*Failed to decode invalid ASCII string\s*", expected):
        return message == "Invalid ASCII input"
    cast_range = re.fullmatch(
        r"ERROR:\s*generic::out_of_range:\s*(int32|int64|uint32|uint64) out of range:\s*([^\s]+)\s*",
        expected,
        re.I,
    )
    if cast_range:
        kind = cast_range[1].upper()
        prefix = f"{kind} cast out of range: "
        if not message.startswith(prefix):
            return False
        try:
            expected_value, actual_value = Decimal(cast_range[2]), Decimal(message[len(prefix):])
            low, high = {"INT32": (-(1 << 31), (1 << 31)-1), "INT64": (-(1 << 63), (1 << 63)-1), "UINT32": (0, (1 << 32)-1), "UINT64": (0, (1 << 64)-1)}[kind]
            return expected_value.is_finite() and actual_value == expected_value and not low <= expected_value <= high
        except InvalidOperation:
            return False
    nonfinite_json = re.fullmatch(
        r"ERROR:\s*generic::out_of_range:\s*(NaN|-?Infinity) is not a valid JSON number\s*", expected
    )
    if nonfinite_json:
        return message == f"{nonfinite_json[1]} is not a valid JSON number"
    json_type_error = re.fullmatch(
        r"ERROR:\s*generic::out_of_range:\s*The provided JSON input is not an? (array|boolean|string|number)\s*",
        expected,
        re.I,
    )
    if json_type_error:
        kind = json_type_error[1].lower()
        article = "an" if kind == "array" else "a"
        return message == f"JSON input is not {article} {kind}"
    if re.match(r"^ERROR:\s*generic::out_of_range:\s*division by zero\b", expected, re.I):
        return message.casefold() == "division by zero"
    if re.fullmatch(
        r"ERROR:\s*generic::out_of_range:\s*Unequal array length in ARRAY_ZIP using STRICT mode\s*",
        expected,
        re.I,
    ):
        return message == "ARRAY_ZIP arrays must have equal lengths in STRICT mode"
    match = re.fullmatch(
        r"ERROR:\s*generic::out_of_range:\s*Array index (-?\d+) is out of bounds\s*",
        expected,
        re.I,
    )
    return bool(match and message == f"Array index {int(match[1])} is out of bounds")


def parameter_from_field(field, cell, directive, unsigned_literals=False, float32_literals=False):
    aliases = {"INTEGER": "INT64", "FLOAT": "FLOAT64", "BOOLEAN": "BOOL", "RECORD": "STRUCT"}
    scalars = {
        "INT64", "FLOAT64", "BOOL", "STRING", "BYTES", "NUMERIC", "BIGNUMERIC",
        "DATE", "TIME", "DATETIME", "TIMESTAMP",
    }

    def parameter_type(field, depth=0):
        if depth > 32:
            raise Unsupported("parameter nesting limit")
        if field.get("mode") == "REPEATED":
            inner = {**field, "mode": "NULLABLE"}
            return {"type": "ARRAY", "arrayType": parameter_type(inner, depth + 1)}
        kind = aliases.get(field.get("type"), field.get("type"))
        if kind == "STRUCT":
            children = field.get("fields")
            if not isinstance(children, list) or not children:
                raise Unsupported("struct parameter type")
            names = [child.get("name") for child in children]
            if any(not isinstance(name, str) or not name for name in names) or len(set(names)) != len(names):
                raise Unsupported("struct parameter field names")
            return {"type": "STRUCT", "structTypes": [
                {"name": child["name"], "type": parameter_type(child, depth + 1)}
                for child in children
            ]}
        if kind not in scalars:
            raise Unsupported("parameter type")
        return {"type": kind}

    def parameter_value(field, cell, depth=0):
        if depth > 32 or not isinstance(cell, dict) or "v" not in cell:
            raise Unsupported("parameter value")
        value = cell["v"]
        if field.get("mode") == "REPEATED":
            if value is None:
                return {"value": None}
            if not isinstance(value, list):
                raise Unsupported("array parameter value")
            if not value:
                if depth:
                    raise Unsupported("ambiguous nested empty array parameter")
                name = re.escape(field.get("name", ""))
                alias = r"\s+(?:AS\s+)?`?" + name + r"`?\s*$"
                candidate = next((part for part in split_items(directive) if re.search(alias, part, re.I)), None)
                if candidate is None:
                    raise Unsupported("ambiguous empty array parameter")
                expr = re.sub(alias, "", candidate, flags=re.I).strip()
                if re.fullmatch(r"CAST\s*\(\s*NULL\s+AS\s+ARRAY\s*<.+>\s*\)", expr, re.I | re.S):
                    return {"value": None}
                if not re.fullmatch(r"(?:ARRAY\s*<.+>\s*)?\[\s*\]", expr, re.I | re.S):
                    raise Unsupported("ambiguous empty array parameter")
            inner = {**field, "mode": "NULLABLE"}
            return {"arrayValues": [parameter_value(inner, item, depth + 1) for item in value]}
        if value is None:
            return {"value": None}
        if aliases.get(field.get("type"), field.get("type")) == "STRUCT":
            children = field.get("fields", [])
            cells = value.get("f") if isinstance(value, dict) else None
            if not isinstance(cells, list) or len(cells) != len(children):
                raise Unsupported("struct parameter value")
            return {"structValues": {
                child["name"]: parameter_value(child, item, depth + 1)
                for child, item in zip(children, cells)
            }}
        if isinstance(value, (list, dict)):
            raise Unsupported("scalar parameter value")
        if field.get("type") == "TIMESTAMP":
            try:
                micros = Decimal(str(value)) * 1_000_000
                if not micros.is_finite() or micros != micros.to_integral_value():
                    raise Unsupported("timestamp parameter precision")
                instant = datetime.datetime(
                    1970, 1, 1, tzinfo=datetime.timezone.utc
                ) + datetime.timedelta(microseconds=int(micros))
            except (InvalidOperation, ValueError, OverflowError):
                raise Unsupported("timestamp parameter value")
            value = instant.isoformat(timespec="microseconds")
        return {"value": value}

    if unsigned_literals and field.get("type") in {"BIGNUMERIC", "INTEGER"} and field.get("mode") != "REPEATED" and isinstance(cell, dict) and isinstance(field.get("name"), str) and field["name"]:
        name = re.escape(field.get("name", ""))
        parts = split_items(directive)
        literal = [re.fullmatch(r"\s*\+?(\d+)\s+(?:AS\s+)?`?" + name + r"`?\s*", part, re.I) for part in parts]
        literal = [match for match in literal if match]
        explicit = [part for part in parts if re.fullmatch(r"\s*CAST\s*\(.*\s+AS\s+UINT64\s*\)\s+(?:AS\s+)?`?" + name + r"`?\s*", part, re.I | re.S)]
        value = cell.get("v")
        try:
            integer = int(value) if value is not None and re.fullmatch(r"\d+", str(value)) else None
        except (ValueError, TypeError):
            integer = None
        if ((field.get("type") == "BIGNUMERIC" and len(literal) == 1 and integer is not None
             and (1 << 63) <= integer < (1 << 64) and integer == int(literal[0][1]))
            or (field.get("type") == "INTEGER" and len(explicit) == 1
                and (value is None or integer is not None and 0 <= integer < (1 << 64)))):
            return {"name": field["name"], "parameterType": {"type": "UINT64"}, "parameterValue": {"value": None if value is None else str(integer)}}
    result = {
        "name": field["name"],
        "parameterType": parameter_type(field),
        "parameterValue": parameter_value(field, cell),
    }
    if float32_literals and field.get("type") == "FLOAT" and field.get("mode") == "REPEATED":
        name = re.escape(field.get("name", ""))
        matches = [re.fullmatch(r"\s*ARRAY\s*<\s*FLOAT\s*>\s*\[(.*?)\]\s+(?:AS\s+)?`?" + name + r"`?\s*", part, re.I | re.S) for part in split_items(directive)]
        matches = [match for match in matches if match]
        if len(matches) == 1 and all(re.fullmatch(r"\s*(?:NULL|[+-]?(?:\d+(?:\.\d*)?|\.\d+)(?:[eE][+-]?\d+)?)\s*", item, re.I) for item in split_items(matches[0][1])):
            result["parameterType"]["arrayType"] = {"type": "FLOAT32"}
    return result


def string_array_literal_parameter(directive):
    match = re.fullmatch(r"\s*ARRAY\s*<\s*STRING\s*>\s*\[(.*)\]\s+(?:AS\s+)?([A-Za-z_][A-Za-z_0-9]*)\s*", directive, re.I | re.S)
    if not match:
        raise Unsupported("unsupported literal parameter")
    values = []
    for item in split_items(match[1]):
        item = item.strip()
        if item.upper() == "NULL":
            values.append({"value": None})
        elif len(item) >= 2 and item[0] in "'\"" and item[-1] == item[0] and item[0] not in item[1:-1] and "\\" not in item and "\n" not in item and "\r" not in item:
            values.append({"value": item[1:-1]})
        else:
            raise Unsupported("unsupported string array literal")
    return {"name": match[2], "parameterType": {"type": "ARRAY", "arrayType": {"type": "STRING"}}, "parameterValue": {"arrayValues": values}}


def parse_json(text):
    def invalid_constant(value):
        raise ValueError(value)

    def unique_object(pairs):
        result = {}
        for key, value in pairs:
            if key in result:
                raise ValueError("duplicate JSON key")
            result[key] = value
        return result

    return json.loads(
        text,
        parse_float=Decimal,
        parse_int=Decimal,
        parse_constant=invalid_constant,
        object_pairs_hook=unique_object,
    )


def json_matches(actual, expected):
    if type(actual) is not type(expected):
        return False
    if isinstance(expected, list):
        return len(actual) == len(expected) and all(
            json_matches(a, b) for a, b in zip(actual, expected)
        )
    if isinstance(expected, dict):
        return actual.keys() == expected.keys() and all(
            json_matches(actual[key], value) for key, value in expected.items()
        )
    return actual == expected


def split_items(text):
    pieces = []
    stack = []
    quote = None
    escaped = False
    start = 0
    pairs = {"<": ">", "[": "]", "{": "}", "(": ")"}
    for i, c in enumerate(text):
        if quote:
            if escaped:
                escaped = False
            elif c == "\\":
                escaped = True
            elif c == quote:
                quote = None
        elif c in "\"'":
            quote = c
        elif c in pairs:
            stack.append(pairs[c])
        elif c == ">" and i > 0 and text[i - 1] == "-":
            continue
        elif c in ">]})":
            if not stack:
                raise Unsupported("unbalanced value")
            expected = stack.pop()
            if c != expected and not (c == ")" and expected == "]"):
                raise Unsupported("unbalanced value")
        elif c == "," and not stack:
            pieces.append(text[start:i].strip())
            start = i + 1
    if quote or stack:
        raise Unsupported("unbalanced value")
    rest = text[start:].strip()
    if rest:
        pieces.append(rest)
    elif pieces:
        raise Unsupported("trailing comma")
    return pieces


def split_map_entry(text):
    quote = None
    escaped = False
    stack = []
    pairs = {"<": ">", "[": "]", "{": "}", "(": ")"}
    for i, c in enumerate(text):
        if quote:
            if escaped:
                escaped = False
            elif c == "\\":
                escaped = True
            elif c == quote:
                quote = None
        elif c in "\"'":
            quote = c
        elif c in pairs:
            stack.append(pairs[c])
        elif c in ">]})":
            if not stack or stack.pop() != c:
                raise Unsupported("map entry")
        elif c == ":" and not stack and i + 1 < len(text) and text[i + 1].isspace():
            return text[:i].strip(), text[i + 1:].strip()
    raise Unsupported("map entry")


def parse_type(text):
    text = text.strip()
    # Field names precede the type; nested type expressions never contain a
    # top-level space before their own closing angle bracket.
    m = re.match(
        r"^(`[^`]+`|[^<>,\[\]{}()]+?)\s+([A-Za-z0-9_]+(?:<.*>)?)$",
        text,
        re.I | re.S,
    )
    name = None
    if m:
        name = m[1].strip().strip("`")
        text = m[2].strip()
    m = re.fullmatch(r"([A-Za-z0-9_]+)(?:<(.*)>)?", text, re.S)
    if not m:
        raise Unsupported("type syntax")
    kind, inner = m[1].upper(), m[2]
    kind = {"FLOAT64": "DOUBLE", "BOOLEAN": "BOOL", "INTEGER": "INT64"}.get(kind, kind)
    if kind == "STRUCT" and inner is not None:
        return Type(kind, tuple(parse_type(x) for x in split_items(inner)), name)
    if kind == "ARRAY" and inner is not None:
        return Type(kind, (parse_type(inner),) if inner.strip() else (), name)
    if kind == "MAP" and inner is not None:
        children = tuple(parse_type(x) for x in split_items(inner))
        if len(children) != 2:
            raise Unsupported("map type")
        return Type(kind, children, name)
    if kind == "RANGE" and inner is not None:
        child = parse_type(inner)
        if child.kind not in {"DATE", "DATETIME", "TIMESTAMP"} or child.name:
            raise Unsupported("range element type")
        return Type(kind, (child,), name)
    if inner is not None:
        raise Unsupported("unsupported composite type")
    if kind not in {
        "BOOL",
        "INT32",
        "INT64",
        "UINT32",
        "UINT64",
        "FLOAT",
        "DOUBLE",
        "STRING",
        "BYTES",
        "NUMERIC",
        "BIGNUMERIC",
        "DATE",
        "TIME",
        "DATETIME",
        "TIMESTAMP",
        "JSON",
        "INTERVAL",
        "VECTOR",
        "UUID",
    }:
        raise Unsupported("unsupported scalar type")
    return Type(kind, name=name)


def parse_scalar(text, typ):
    if text == "NULL":
        return None
    if typ.kind == "JSON":
        try:
            return JsonValue(parse_json(text))
        except (ValueError, TypeError) as e:
            raise Unsupported("JSON value") from e
    if typ.kind == "INTERVAL":
        return parse_interval(text.strip("\"'"))
    if typ.kind == "UUID":
        try:
            return str(uuid.UUID(text.strip("\"'")))
        except ValueError as e:
            raise Unsupported("UUID value") from e
    if typ.kind == "BOOL":
        if text.lower() not in ("true", "false"):
            raise Unsupported("boolean")
        return text.lower() == "true"
    if typ.kind in {
        "INT32",
        "INT64",
        "UINT32",
        "UINT64",
        "FLOAT",
        "DOUBLE",
        "NUMERIC",
        "BIGNUMERIC",
    }:
        try:
            return Decimal(text)
        except InvalidOperation as e:
            raise Unsupported("number") from e
    if typ.kind in {"STRING", "BYTES"}:
        try:
            literal = text
            if not literal.startswith(('"', "'", 'b"', "b'")):
                raise Unsupported("string")
            value = ast.literal_eval(literal)
            if typ.kind == "BYTES":
                return value if isinstance(value, bytes) else value.encode("utf-8")
            if not isinstance(value, str):
                raise Unsupported("string")
            return value
        except (ValueError, SyntaxError) as e:
            raise Unsupported("string") from e
    if typ.kind in {"DATE", "TIME", "DATETIME", "TIMESTAMP"}:
        return text.strip("\"'")
    raise Unsupported("scalar")


def parse_value(text, typ, allow_null_arrays=False, literal_containers=False):
    text = text.strip()
    if text == "NULL":
        return None
    if typ.kind == "VECTOR":
        match = re.fullmatch(r"VECTOR\(\[(.*)\]\)", text, re.S)
        if not match:
            raise Unsupported("vector value")
        return Sequence(tuple(parse_scalar(value, Type("FLOAT")) for value in split_items(match[1])), element_type=Type("FLOAT"))
    if typ.kind == "MAP":
        if not text.startswith("{") or not text.endswith("}"):
            raise Unsupported("map value")
        return MapValue(tuple(
            tuple(parse_value(value, child, allow_null_arrays, True) for value, child in zip(split_map_entry(entry), typ.children))
            for entry in split_items(text[1:-1])
        ))
    if typ.kind == "RANGE":
        match = re.fullmatch(r"\[\s*(.*?)\s*,\s*(.*?)\s*\)", text, re.S)
        if not match:
            raise Unsupported("range value")

        def bound(value):
            value = value.strip()
            if value.upper() in {"NULL", "UNBOUNDED"}:
                return None
            if not value:
                raise Unsupported("range boundary")
            return value.strip("\"'")

        return RangeValue(bound(match[1]), bound(match[2]))
    if typ.kind == "STRUCT":
        if not text.startswith("{") or not text.endswith("}"):
            raise Unsupported("struct")
        cells = split_items(text[1:-1])
        if len(cells) != len(typ.children):
            raise Unsupported("struct arity")
        return tuple(parse_value(v, t, allow_null_arrays, literal_containers) for v, t in zip(cells, typ.children))
    if typ.kind == "ARRAY":
        if literal_containers and text.startswith("[") and text.endswith("]") and typ.children:
            return Sequence(tuple(parse_value(v, typ.children[0], allow_null_arrays, True) for v in split_items(text[1:-1])), element_type=typ.children[0])
        m = re.fullmatch(r"ARRAY<(.*?)>\s*(\[.*\]|\(NULL\))", text, re.S)
        if not m:
            raise Unsupported("null or untyped array")
        actual_type = (
            parse_type(m[1])
            if m[1].strip()
            else (typ.children[0] if typ.children else None)
        )
        if actual_type is None:
            raise Unsupported("unknown array type")
        if m[2] == "(NULL)":
            if not allow_null_arrays:
                raise Unsupported("null or untyped array")
            return NullArray(actual_type)
        body = m[2][1:-1].strip()
        unordered = body.startswith("unknown order:")
        for prefix in ("unknown order:", "known order:"):
            if body.startswith(prefix):
                body = body[len(prefix) :].strip()
                break
        return Sequence(
            tuple(parse_value(v, actual_type, allow_null_arrays, literal_containers) for v in split_items(body)),
            unordered,
            actual_type,
        )
    return parse_scalar(text, typ)


def parse_dml_expected(text):
    text = text.strip()
    note = "NOTE: Reference implementation reports non-determinism."
    if text.endswith(note):
        text = text[: -len(note)].rstrip()
    elif "\nNOTE:" in text:
        raise Unsupported("unrecognized note")
    match = re.fullmatch(
        r"\s*STRUCT\s*<\s*num_rows_modified\s+INT64\s*,\s*all_rows\s+ARRAY\s*<>\s*(,\s*returning_rows\s+ARRAY\s*<>\s*)?>\s*\{(.*)\}\s*",
        text,
        re.I | re.S,
    )
    if not match:
        raise Unsupported("DML result envelope")
    values = split_items(match[2])
    if len(values) != (3 if match[1] else 2) or not re.fullmatch(r"\d+", values[0]):
        raise Unsupported("DML result values")
    parsed = []
    for value in values[1:]:
        rows = parse_value(value, Type("ARRAY"), allow_null_arrays=True)
        if not isinstance(rows, Sequence) or rows.element_type is None:
            raise Unsupported("DML row type")
        if rows.element_type.kind != "STRUCT":
            row_type = Type("STRUCT", (rows.element_type,))
            rows = Sequence(tuple((value,) for value in rows.values), rows.unordered, row_type)
        else:
            row_type = rows.element_type
        parsed.append((row_type, rows))
    return int(values[0]), parsed[0], parsed[1] if len(parsed) == 2 else None


def dml_affected_rows_match(response, expected):
    value = response.get("numDmlAffectedRows")
    if isinstance(value, bool) or not isinstance(value, (str, int)):
        return False
    text = str(value)
    return bool(re.fullmatch(r"[0-9]+", text)) and int(text) == expected


def dml_state_projection(parsed):
    row_type, rows = parsed
    fields = list(row_type.children)
    values = [list(row) for row in rows.values]
    checks = []
    names = {field.name.casefold() for field in fields if field.name}
    for index, field in enumerate(fields):
        if field.kind != "ARRAY":
            continue
        if not field.name or not re.fullmatch(r"[A-Za-z_][A-Za-z_0-9]*", field.name):
            raise Unsupported("DML array field name")
        types = {
            row[index].element_type
            for row in values
            if isinstance(row[index], (Sequence, NullArray))
        }
        if field.children:
            types.add(field.children[0])
        if len(types) != 1:
            raise Unsupported("DML array element type")
        element = types.pop()
        fields[index] = Type("ARRAY", (element,), field.name)
        marker = f"__bq_array_null_{index}"
        if marker.casefold() in names:
            raise Unsupported("DML array marker collision")
        checks.append(f"`{field.name}` IS NULL AS `{marker}`")
        for row in values:
            is_null = row[index] is None or isinstance(row[index], NullArray)
            if is_null:
                row[index] = VerifiedNullArray(element)
            row.append(is_null)
        fields.append(Type("BOOL", name=marker))
    return checks, (
        Type("STRUCT", tuple(fields), row_type.name),
        Sequence(tuple(tuple(row) for row in values), rows.unordered),
    )


def parse_null_array_expected(text):
    match = re.fullmatch(
        r"\s*ARRAY<STRUCT<ARRAY<>>>\s*\[\s*\{\s*(ARRAY<.+>)\(NULL\)\s*\}\s*\]\s*",
        text,
        re.S,
    )
    if not match:
        raise Unsupported("null array result envelope")
    result = parse_type(match[1])
    if result.kind != "ARRAY" or len(result.children) != 1:
        raise Unsupported("null array result type")
    return result


def compare_null_array_response(response, expected):
    fields = response.get("schema", {}).get("fields", [])
    rows = response.get("rows", [])
    return (
        response.get("jobComplete", True)
        and int(response.get("totalRows", len(rows))) == 1
        and len(fields) == 2
        and fields[0].get("name") == "__bq_is_null"
        and fields[0].get("type") in ("BOOLEAN", "BOOL")
        and fields[1].get("name") == "__bq_null_array"
        and schema_matches(expected, fields[1])
        and len(rows) == 1
        and len(rows[0].get("f", [])) == 2
        and str(rows[0]["f"][0].get("v")).lower() == "true"
        and rows[0]["f"][1].get("v") in (None, [])
    )


def parse_expected(text, allow_null_arrays=False):
    text = text.strip()
    while text.startswith("#"):
        _, separator, text = text.partition("\n")
        if not separator:
            raise Unsupported("result envelope")
        text = text.lstrip()
    if "\nERROR:" in text:
        raise Unsupported("conditional expectation")
    note = "NOTE: Reference implementation reports non-determinism."
    if text.endswith(note):
        text = text[: -len(note)].rstrip()
    elif "\nNOTE:" in text:
        raise Unsupported("unrecognized note")
    unordered = text.startswith("unknown order:")
    if unordered:
        text = text[len("unknown order:") :].strip()
    elif text.startswith("known order:"):
        text = text[len("known order:") :].strip()
    if not text.startswith("ARRAY<STRUCT<"):
        raise Unsupported("result envelope")
    # The result type may itself contain nested angle brackets.
    depth = 0
    end = None
    for i, c in enumerate(text):
        if c == "<":
            depth += 1
        elif c == ">":
            depth -= 1
            if depth == 0:
                end = i + 1
                break
    if end is None:
        raise Unsupported("result type")
    envelope = parse_type(text[:end])
    if (
        envelope.kind != "ARRAY"
        or len(envelope.children) != 1
        or envelope.children[0].kind != "STRUCT"
    ):
        raise Unsupported("result type")
    body = text[end:].strip()
    if not body.startswith("[") or not body.endswith("]"):
        raise Unsupported("result rows")
    body = body[1:-1].strip()
    for prefix in ("unknown order:", "known order:"):
        if body.startswith(prefix):
            unordered |= prefix.startswith("unknown")
            body = body[len(prefix) :].strip()
            break
    row_type = envelope.children[0]
    rows = Sequence(
        tuple(parse_value(v, row_type, allow_null_arrays) for v in split_items(body)), unordered
    )
    return row_type, rows


def null_array_probe_is_stable(sql, expected):
    if "NOTE: Reference implementation reports non-determinism." in expected:
        return False
    return not re.search(
        r"\b(?:RAND|GENERATE_UUID|CURRENT_TIMESTAMP|CURRENT_DATE|CURRENT_TIME|CURRENT_DATETIME|CURRENT_USER|SESSION_USER)\b",
        sql,
        re.I,
    )


def select_array_projection(parsed):
    row_type, rows = parsed
    fields = tuple(
        Type(field.kind, field.children, f"__bq_col_{index}")
        for index, field in enumerate(row_type.children)
    )
    checks, projected = dml_state_projection((Type("STRUCT", fields), rows))
    if not checks:
        raise Unsupported("no top-level arrays")
    return [field.name for field in fields], checks, projected


def schema_matches(typ, field):
    aliases = {
        "INT64": {"INTEGER", "INT64"},
        "INT32": {"INTEGER", "INT64"},
        "UINT32": {"INTEGER", "INT64"},
        "UINT64": {"INTEGER", "INT64"},
        "DOUBLE": {"FLOAT", "FLOAT64"},
        "FLOAT": {"FLOAT", "FLOAT64"},
        "BOOL": {"BOOLEAN", "BOOL"},
        "STRUCT": {"RECORD", "STRUCT"},
    }
    if typ.name is not None and field.get("name", "").casefold() != typ.name.casefold():
        return False
    if typ.kind == "VECTOR":
        fields = field.get("fields", [])
        return field.get("type", "").upper() in {"RECORD", "STRUCT"} and field.get("mode") != "REPEATED" and len(fields) == 1 and fields[0].get("name") == "__bq_vector" and schema_matches(Type("ARRAY", (Type("FLOAT"),)), fields[0])
    if typ.kind == "MAP":
        if field.get("type", "").upper() not in {"RECORD", "STRUCT"} or field.get("mode") == "REPEATED":
            return False
        fields = field.get("fields", [])
        if len(fields) != 1 or fields[0].get("name") != "__bq_map" or fields[0].get("mode") != "REPEATED" or fields[0].get("type", "").upper() not in {"RECORD", "STRUCT"}:
            return False
        entries = fields[0].get("fields", [])
        return len(entries) == 2 and [f.get("name") for f in entries] == ["key", "value"] and all(
            schema_matches(child, entry) for child, entry in zip(typ.children, entries)
        )
    if typ.kind == "ARRAY":
        if typ.children and typ.children[0].kind == "ARRAY":
            raise Unsupported(
                "nested arrays have no BigQuery REST schema representation"
            )
        if field.get("mode") != "REPEATED":
            return False
        return not typ.children or schema_matches(
            typ.children[0],
            {**field, "mode": "NULLABLE", "name": typ.children[0].name or ""},
        )
    if field.get("type", "").upper() not in aliases.get(typ.kind, {typ.kind}):
        return False
    if typ.kind == "RANGE":
        return (
            len(typ.children) == 1
            and field.get("rangeElementType", {}).get("type", "").upper()
            == typ.children[0].kind
        )
    if typ.kind == "STRUCT":
        fields = field.get("fields", [])
        return len(fields) == len(typ.children) and all(
            schema_matches(t, f) for t, f in zip(typ.children, fields)
        )
    return True


def value_matches(actual, expected, typ, field):
    if not schema_matches(typ, field):
        return False
    if isinstance(expected, VerifiedNullArray):
        return actual is None or actual == []
    if isinstance(expected, VisibleNullArray):
        return actual is None and schema_matches(Type("ARRAY", (expected.element_type,), typ.name), field)
    if isinstance(expected, NullArray):
        raise Unsupported("null array requires a null marker")
    if expected is None:
        if typ.kind == "ARRAY":
            raise Unsupported("null array requires a null marker")
        return actual is None
    if actual is None:
        return False
    if typ.kind == "VECTOR":
        if not isinstance(actual, dict):
            return False
        cells = actual.get("f", [])
        return len(cells) == 1 and isinstance(expected, Sequence) and value_matches(cells[0].get("v"), expected, Type("ARRAY", (Type("FLOAT"),)), field["fields"][0])
    if typ.kind == "MAP":
        if not isinstance(actual, dict) or not isinstance(expected, MapValue):
            return False
        cells = actual.get("f", [])
        if len(cells) != 1 or not isinstance(cells[0].get("v"), list):
            return False
        entries = cells[0]["v"]
        entry_fields = field["fields"][0]["fields"]
        def entry_matches(actual_entry, expected_entry):
            if not isinstance(actual_entry, dict) or not isinstance(actual_entry.get("v"), dict):
                return False
            values = actual_entry["v"].get("f", [])
            return len(values) == 2 and all(
                value_matches(cell.get("v"), value, child, entry_field)
                for cell, value, child, entry_field in zip(values, expected_entry, typ.children, entry_fields)
            )
        return sequence_matches(entries, Sequence(expected.entries, unordered=True), entry_matches)
    if typ.kind == "INTERVAL":
        try:
            return isinstance(actual, str) and parse_interval(actual) == expected
        except Unsupported:
            return False
    if typ.kind == "RANGE":
        if not isinstance(actual, str):
            return False
        match = re.fullmatch(r"\[\s*(.*?)\s*,\s*(.*?)\s*\)", actual, re.S)
        if not match:
            return False
        kind = typ.children[0].kind

        def normalize(value, actual_value):
            value = value.strip()
            if value.upper() in {"NULL", "UNBOUNDED"}:
                return None
            try:
                fraction = re.search(r"\.(\d+)", value)
                if (
                    fraction
                    and len(fraction[1]) > 6
                    and any(c != "0" for c in fraction[1][6:])
                ):
                    raise Unsupported("range boundary precision")
                if kind == "DATE":
                    return datetime.date.fromisoformat(value)
                if kind == "DATETIME":
                    result = datetime.datetime.fromisoformat(value.replace("T", " "))
                    if result.tzinfo is not None:
                        raise Unsupported("range datetime timezone")
                    return result
                if actual_value:
                    micros = Decimal(value) * 1_000_000
                    if micros != micros.to_integral_value():
                        raise Unsupported("range timestamp precision")
                    return datetime.datetime(
                        1970, 1, 1, tzinfo=datetime.timezone.utc
                    ) + datetime.timedelta(microseconds=int(micros))
                result = datetime.datetime.fromisoformat(value.replace("Z", "+00:00"))
                if result.tzinfo is None:
                    raise Unsupported("range timestamp timezone")
                return result.astimezone(datetime.timezone.utc)
            except (ValueError, OverflowError, InvalidOperation) as e:
                if actual_value and not isinstance(e, Unsupported):
                    return object()
                raise Unsupported("range boundary representation") from e

        return all(
            normalize(a, True) == (None if e is None else normalize(e, False))
            for a, e in zip(match.groups(), (expected.start, expected.end))
        )
    if typ.kind == "STRUCT":
        fields = field.get("fields", [])
        values = actual.get("f", []) if isinstance(actual, dict) else []
        return len(fields) == len(expected) == len(values) and all(
            value_matches(v.get("v"), e, t, f)
            for v, e, t, f in zip(values, expected, typ.children, fields)
        )
    if typ.kind == "ARRAY":
        if not isinstance(actual, list):
            return False
        vals = [v.get("v") for v in actual if isinstance(v, dict)]
        if len(vals) != len(actual) or len(vals) != len(expected.values):
            return False
        child = typ.children[0] if typ.children else expected.element_type
        if child is None:
            raise Unsupported("array element type")
        if child.kind == "ARRAY":
            raise Unsupported(
                "nested arrays have no BigQuery REST schema representation"
            )
        if not schema_matches(
            child, {**field, "mode": "NULLABLE", "name": child.name or ""}
        ):
            return False
        return sequence_matches(
            vals,
            expected,
            lambda a, e: value_matches(
                a, e, child, {**field, "mode": "NULLABLE", "name": child.name or ""}
            ),
        )
    if typ.kind == "BYTES":
        try:
            return base64.b64decode(actual, validate=True) == expected
        except (ValueError, TypeError):
            return False
    if typ.kind == "JSON":
        try:
            return json_matches(parse_json(actual), expected.value)
        except (ValueError, TypeError):
            return False
    if typ.kind == "BOOL":
        return str(actual).lower() == str(expected).lower()
    if typ.kind in {
        "INT32",
        "INT64",
        "UINT32",
        "UINT64",
        "FLOAT",
        "DOUBLE",
        "NUMERIC",
        "BIGNUMERIC",
    }:
        try:
            value = Decimal(str(actual))
            if typ.kind == "FLOAT" and expected.is_finite():
                try:
                    expected = Decimal(
                        str(struct.unpack("!f", struct.pack("!f", float(expected)))[0])
                    )
                except (OverflowError, ValueError):
                    raise Unsupported("float32 representation")
            bounds = {
                "INT32": (-(2**31), 2**31 - 1),
                "UINT32": (0, 2**32 - 1),
                "UINT64": (0, 2**64 - 1),
            }
            if typ.kind in bounds and not (
                bounds[typ.kind][0] <= value <= bounds[typ.kind][1]
            ):
                return False
            if value.is_nan() or expected.is_nan():
                return value.is_nan() and expected.is_nan()
            if (
                typ.kind in {"FLOAT", "DOUBLE"}
                and value.is_finite()
                and expected.is_finite()
            ):
                x, y = float(value), float(expected)
                if x == y:
                    return True
                if not math.isfinite(x) or not math.isfinite(y):
                    return False
                epsilon, min_exponent = (2.0**-23, -125) if typ.kind == "FLOAT" else (2.0**-52, -1021)
                zero_margin = 16 * epsilon
                magnitude = max(abs(x), abs(y))
                margin = zero_margin if magnitude <= zero_margin else 16 * math.ldexp(epsilon, max(min_exponent, math.frexp(magnitude)[1] - 1))
                return abs(x - y) <= margin
            return value == expected
        except InvalidOperation:
            return False
    if typ.kind == "TIMESTAMP":
        try:
            micros = Decimal(str(actual)) * 1_000_000
            if not micros.is_finite() or micros != micros.to_integral_value():
                raise Unsupported("timestamp precision")
            a = datetime.datetime(
                1970, 1, 1, tzinfo=datetime.timezone.utc
            ) + datetime.timedelta(microseconds=int(micros))
            fraction = re.search(r"\.(\d+)", expected)
            if fraction and any(c != "0" for c in fraction[1][6:]):
                raise Unsupported("timestamp precision")
            b = datetime.datetime.fromisoformat(expected.replace("Z", "+00:00"))
            if b.tzinfo is None:
                raise Unsupported("timestamp timezone")
            return a == b.astimezone(datetime.timezone.utc)
        except (InvalidOperation, ValueError, OverflowError, OSError):
            raise Unsupported("timestamp representation")
    if typ.kind in {"TIME", "DATETIME"}:

        def normalize_civil(value):
            value = str(value).replace("T", " ")
            head, dot, fraction = value.partition(".")
            if dot and (not fraction or not fraction.isdigit()):
                raise Unsupported("civil time representation")
            fraction = fraction.rstrip("0")
            return head + ("." + fraction if fraction else "")

        return normalize_civil(actual) == normalize_civil(expected)
    return str(actual) == expected


def sequence_matches(actual, expected, equals):
    if len(actual) != len(expected.values):
        return False
    if not expected.unordered:
        return all(equals(a, b) for a, b in zip(actual, expected.values))
    remaining = list(actual)
    for value in expected.values:
        for i, candidate in enumerate(remaining):
            if equals(candidate, value):
                remaining.pop(i)
                break
        else:
            return False
    return True


def type_mapped(typ, values):
    if typ.kind in {"INT32", "UINT32", "UINT64", "FLOAT"}:
        return True
    if any(type_mapped(child, ()) for child in typ.children):
        return True
    if isinstance(values, NullArray):
        return type_mapped(values.element_type, ())
    if isinstance(values, Sequence):
        return (
            values.element_type is not None and type_mapped(values.element_type, ())
        ) or any(type_mapped(typ, value) for value in values.values)
    if isinstance(values, tuple):
        return any(
            type_mapped(child, value) for child, value in zip(typ.children, values)
        )
    return False


def logical_type_mapped(typ, values, kind):
    if typ.kind == kind or any(logical_type_mapped(child, (), kind) for child in typ.children):
        return True
    if isinstance(values, NullArray):
        return logical_type_mapped(values.element_type, (), kind)
    if isinstance(values, Sequence):
        return (values.element_type is not None and logical_type_mapped(values.element_type, (), kind)) or any(
            logical_type_mapped(typ, value, kind) for value in values.values
        )
    if isinstance(values, tuple):
        return any(logical_type_mapped(child, value, kind) for child, value in zip(typ.children, values))
    return False


def map_type_mapped(typ, values):
    return logical_type_mapped(typ, values, "MAP")


def uuid_string_mapping(typ, value):
    mapped_type = Type(
        "STRING" if typ.kind == "UUID" else typ.kind,
        tuple(uuid_string_mapping(child, None)[0] for child in typ.children),
        typ.name,
    )
    if isinstance(value, NullArray):
        return mapped_type, type(value)(uuid_string_mapping(value.element_type, None)[0])
    if isinstance(value, Sequence):
        element = value.element_type
        mapped_element = uuid_string_mapping(element, None)[0] if element else None
        child = (typ.children[0] if typ.children else element) if typ.kind == "ARRAY" else typ
        if child:
            return mapped_type, Sequence(tuple(uuid_string_mapping(child, v)[1] for v in value.values), value.unordered, mapped_element)
    if isinstance(value, tuple) and typ.kind == "STRUCT":
        return mapped_type, tuple(uuid_string_mapping(t, v)[1] for t, v in zip(typ.children, value))
    return mapped_type, value


def visible_null_arrays(value):
    if isinstance(value, NullArray):
        return VisibleNullArray(value.element_type)
    if isinstance(value, Sequence):
        return Sequence(tuple(visible_null_arrays(v) for v in value.values), value.unordered, value.element_type)
    if isinstance(value, tuple):
        return tuple(visible_null_arrays(v) for v in value)
    return value


def probed_type_matches(expected, values, actual):
    if expected.kind != actual.kind:
        return False
    if expected.name and expected.name.casefold() != (actual.name or "").casefold():
        return False
    if expected.kind == "ARRAY":
        if len(actual.children) != 1:
            return False
        candidates = list(expected.children)
        candidates.extend(v.element_type for v in values if isinstance(v, (Sequence, NullArray)) and v.element_type)
        elements = tuple(item for v in values if isinstance(v, Sequence) for item in v.values)
        return all(probed_type_matches(child, elements, actual.children[0]) for child in candidates)
    if len(expected.children) != len(actual.children):
        return False
    return all(probed_type_matches(child, tuple(v[i] for v in values if isinstance(v, tuple) and len(v) > i), actual.children[i]) for i, child in enumerate(expected.children))


def nested_array_value_matches(actual, expected, typ, rest_array=False):
    if isinstance(expected, NullArray):
        return actual is None
    if expected is None:
        return actual is None
    if typ.kind == "ARRAY":
        if not isinstance(actual, list) or not isinstance(expected, Sequence) or len(typ.children) != 1:
            return False
        if rest_array:
            if not all(isinstance(item, dict) and set(item) == {"v"} for item in actual):
                return False
            actual = [item["v"] for item in actual]
        return sequence_matches(actual, expected, lambda a, e: nested_array_value_matches(a, e, typ.children[0]))
    if typ.kind == "STRUCT":
        if not isinstance(actual, dict) or not isinstance(expected, tuple) or len(expected) != len(typ.children):
            return False
        names = [child.name for child in typ.children]
        if any(not name for name in names) or len(set(names)) != len(names) or set(actual) != set(names):
            raise Unsupported("nested array struct names")
        return all(nested_array_value_matches(actual[name], value, child) for name, value, child in zip(names, expected, typ.children))
    if typ.kind == "INT64":
        return isinstance(actual, int) and not isinstance(actual, bool) and Decimal(actual) == expected
    if typ.kind == "STRING":
        return isinstance(actual, str) and actual == expected
    if typ.kind == "BOOL":
        return isinstance(actual, bool) and actual is expected
    if typ.kind in {"DOUBLE", "FLOAT"}:
        if isinstance(actual, bool) or not isinstance(actual, (int, float, str)):
            return False
        return value_matches(actual, expected, typ, {"type": "FLOAT", "mode": "NULLABLE"})
    if typ.kind == "UUID":
        try:
            return isinstance(actual, str) and str(uuid.UUID(actual)) == expected
        except ValueError:
            return False
    if typ.kind == "BIGNUMERIC" and isinstance(actual, dict) and set(actual) == {"__bq_bignumeric"}:
        actual = actual["__bq_bignumeric"]
    if typ.kind in {"NUMERIC", "BIGNUMERIC", "BYTES", "DATE", "TIME", "DATETIME"}:
        return isinstance(actual, str) and value_matches(actual, expected, typ, {"type": typ.kind, "mode": "NULLABLE"})
    raise Unsupported("nested array element type")


def nested_array_type(typ, values):
    if typ.kind != "ARRAY":
        return False
    return any(child.kind == "ARRAY" for child in typ.children) or any(
        isinstance(v, (Sequence, NullArray)) and v.element_type and v.element_type.kind == "ARRAY" for v in values
    )


def compare_nested_response(response, parsed, types, aliases, null_arrays_visible=False):
    row_type, expected = parsed
    row_type = explicit_names(row_type, {name.casefold() for name in aliases})
    fields = response.get("schema", {}).get("fields", [])
    rows = response.get("rows", [])
    if not response.get("jobComplete", True) or int(response.get("totalRows", len(rows))) != len(rows):
        raise Unsupported("incomplete response")
    if len(fields) != len(row_type.children):
        return False
    nested = set()
    for i, (typ, field) in enumerate(zip(row_type.children, fields)):
        values = tuple(row[i] for row in expected.values)
        if nested_array_type(typ, values):
            if not null_arrays_visible and any(isinstance(v, NullArray) for v in values):
                raise Unsupported("top-level null array requires a null marker")
            if (typ.name and typ.name.casefold() != field.get("name", "").casefold()) or field.get("mode") != "REPEATED" or field.get("type") != "STRING" or i not in types:
                return False
            nested.add(i)
        else:
            mapped, _ = uuid_string_mapping(typ, None)
            if not schema_matches(mapped, field):
                return False

    def row_matches(row, values):
        cells = row.get("f", [])
        if len(cells) != len(values):
            return False
        for i, (cell, value, typ, field) in enumerate(zip(cells, values, row_type.children, fields)):
            if i in nested:
                if not nested_array_value_matches(cell.get("v"), value, types[i], True):
                    return False
            else:
                mapped_type, mapped_value = uuid_string_mapping(typ, value)
                if not value_matches(cell.get("v"), mapped_value, mapped_type, field):
                    return False
        return True

    return sequence_matches(rows, expected, row_matches)


def explicit_aliases(sql):
    matches = re.findall(r"\bAS\s+(?:`((?:\\.|[^`])+)`|([A-Za-z_][A-Za-z_0-9]*))", sql, re.I)
    if any("\\" in quoted for quoted, _ in matches):
        raise Unsupported("escaped alias name")
    return [quoted or bare for quoted, bare in matches]


def explicit_names(typ, aliases):
    counts = {}
    for child in typ.children:
        if child.name:
            key = child.name.casefold()
            counts[key] = counts.get(key, 0) + 1
    children = []
    for child in typ.children:
        value = explicit_names(child, aliases)
        if child.name and counts[child.name.casefold()] > 1:
            value = Type(value.kind, value.children)
        children.append(value)
    name = typ.name if typ.name and typ.name.casefold() in aliases else None
    return Type(typ.kind, tuple(children), name)


def compare_response(response, parsed, aliases=None):
    row_type, expected = parsed
    if aliases is not None:
        row_type = explicit_names(row_type, {name.casefold() for name in aliases})
    fields = response.get("schema", {}).get("fields", [])
    actual = response.get("rows", [])
    if not response.get("jobComplete", True) or int(
        response.get("totalRows", len(actual))
    ) != len(actual):
        raise Unsupported("incomplete response")
    if len(fields) != len(row_type.children) or not all(
        schema_matches(typ, field) for typ, field in zip(row_type.children, fields)
    ):
        return False

    def row_matches(row, values):
        cells = row.get("f", [])
        return len(cells) == len(values) and all(
            value_matches(cell.get("v"), value, typ, field)
            for cell, value, typ, field in zip(cells, values, row_type.children, fields)
        )

    return sequence_matches(actual, expected, row_matches)
