import re


_CONSTRUCTOR = re.compile(
    r"\(\s*SELECT\s+AS\s+`?([\w.]+)`?\s+([^()]*)\)\s+(?:AS\s+)?(\w+)",
    re.I,
)
_LITERAL = r"(?:-?\d+|'[^'\\]*'|\"[^\"\\]*\")"
_FIELD = re.compile(rf"\s*({_LITERAL}|\[(?:\s*{_LITERAL}\s*,?)*\])\s+(?:AS\s+)?(\w+)\s*(?:,|$)", re.I)
_NON_CODE = re.compile(r"--[^\n]*|/\*.*?\*/|'(?:\\.|''|[^'\\])*'|\"(?:\\.|\"\"|[^\"\\])*\"", re.S)


def fixture_reference(sql, name):
    sql = _NON_CODE.sub(' ', sql)
    identifier = r"`?" + re.escape(name) + r"`?(?!\w)"
    if not re.search(r"(?<!\w)" + identifier, sql, re.I):
        return None
    return bool(re.search(r"\b(?:FROM|JOIN|TABLE)\s+(?:`?[\w.]+`?\s*\.\s*)?" + identifier, sql, re.I))


def map_fixture(sql, contents, checkout):
    if not re.match(r"\s*CREATE\s+(?:TEMP(?:ORARY)?\s+)?TABLE\b", sql, re.I):
        return None
    names = re.search(r"\[load_proto_names=([^]]+)\]", contents)
    files = re.search(r"\[load_proto_files=([^]]+)\]", contents)
    matches = list(_CONSTRUCTOR.finditer(sql))
    if not names or not files or not matches:
        return None
    declared = {n.strip() for n in names[1].split(',')}
    schemas = {}
    for path in files[1].split(','):
        path = path.strip()
        if not re.fullmatch(r"[\w/.-]+\.proto", path) or '..' in path.split('/'):
            return None
        try:
            resolved = (checkout / path).resolve()
            if not resolved.is_relative_to(checkout.resolve()):
                return None
            source = resolved.read_text()
        except OSError:
            return None
        package = re.search(r"\bpackage\s+([\w.]+)\s*;", source)
        if not package:
            continue
        for msg in re.finditer(r"\bmessage\s+(\w+)\s*\{([^{}]*)\}", source):
            fields = {}
            for f in re.finditer(r"\b(optional|repeated)\s+(int32|int64|string)\s+(\w+)\s*=\s*\d+\s*;", msg[2]):
                fields[f[3].lower()] = (f[1], f[2])
            schemas[package[1] + '.' + msg[1]] = fields
    aliases = {}
    for m in matches:
        if m[1] not in declared or m[1] not in schemas:
            return None
        fields = {}
        pos = 0
        while pos < len(m[2]):
            field = _FIELD.match(m[2], pos)
            if not field:
                return None
            value, name = field[1], field[2].lower()
            decl = schemas[m[1]].get(name)
            if not decl or name in fields:
                return None
            repeated, kind = decl
            if (repeated == 'repeated') != value.startswith('['):
                return None
            values = re.findall(_LITERAL, value)
            if not values or any((kind == 'string') != v.startswith(("'", '"')) for v in values):
                return None
            if kind != 'string' and any(not -(2**(31 if kind == 'int32' else 63)) <= int(v) < 2**(31 if kind == 'int32' else 63) for v in values):
                return None
            fields[name] = kind
            pos = field.end()
        alias = m[3].lower()
        if alias in aliases and aliases[alias] != fields:
            return None
        aliases[alias] = fields
    mapped = _CONSTRUCTOR.sub(lambda m: re.sub(r"SELECT\s+AS\s+`?[\w.]+`?", "SELECT AS STRUCT", m[0], count=1, flags=re.I), sql)
    if re.search(r"\bSELECT\s+AS\s+`?(?:" + '|'.join(map(re.escape, declared)) + r")\b", mapped, re.I):
        return None
    return mapped, aliases


def eligible_query(sql, expected, aliases, table=None):
    if not re.match(r"\s*(?:SELECT|WITH)\b", sql, re.I) or re.search(r"\b(?:PROTO|ENUM)\s*<", expected, re.I):
        return False
    if re.search(r"(?:\bSELECT\s+(?:\w+\.)?\*|\b(?:TYPEOF|TO_JSON|TO_JSON_STRING)\s*\()", sql, re.I):
        return False
    for alias, fields in aliases.items():
        pattern = r"\b" + re.escape(alias) + r"\s*\.\s*(\w+)"
        for match in re.finditer(pattern, sql, re.I):
            if fields.get(match[1].lower()) not in ('string', 'int64'):
                return False
        sql = re.sub(pattern, '', sql, flags=re.I)
        if re.search(r"\b" + re.escape(alias) + r"\b", sql, re.I):
            return False
    if table:
        pattern = r"\b(?:FROM|JOIN)\s+`?" + re.escape(table) + r"`?(?:\s+(?:AS\s+)?(\w+))?"
        bindings = []
        keywords = {'where', 'join', 'on', 'group', 'order', 'having', 'limit', 'union', 'cross', 'left', 'right', 'full', 'inner'}
        for match in re.finditer(pattern, sql, re.I):
            name = match[1]
            if name and name.lower() not in keywords:
                bindings.append(name)
        sql = re.sub(pattern, '', sql, flags=re.I)
        for name in bindings + [table]:
            if re.search(r"\b" + re.escape(name) + r"\b(?!\s*\.)", sql, re.I):
                return False
    return True
