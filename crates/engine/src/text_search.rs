use duckdb::{
    arrow::{
        array::{Array, BooleanArray, RecordBatch, StringArray},
        datatypes::DataType,
    },
    vscalar::arrow::{ArrowFunctionSignature, VArrowScalar},
};
use serde_json::Value;
use std::{error::Error, sync::Arc};
use unicode_normalization::UnicodeNormalization;

type E = Box<dyn Error>;
const DELIMS: &str = "[]<>(){}|!;,\'\"*&?+/:=@.-$%\\_ \n\r\t";

struct Analyzer {
    name: String,
    delimiters: Vec<String>,
    pattern: Option<regex::Regex>,
    filters: Vec<Value>,
}
impl Analyzer {
    fn new(name: &str, options: &str) -> Result<Self, E> {
        let options: Value = serde_json::from_str(options)?;
        let object = options.as_object().ok_or("invalid analyzer options")?;
        let name = name.to_ascii_uppercase();
        if !matches!(
            name.as_str(),
            "LOG_ANALYZER" | "PATTERN_ANALYZER" | "NO_OP_ANALYZER"
        ) {
            return Err("invalid analyzer".into());
        }
        if name == "NO_OP_ANALYZER" && !object.is_empty() {
            return Err("NO_OP_ANALYZER does not accept options".into());
        }
        if object
            .keys()
            .any(|k| !matches!(k.as_str(), "delimiters" | "patterns" | "token_filters"))
        {
            return Err("invalid analyzer option".into());
        }
        if (name != "LOG_ANALYZER" && object.contains_key("delimiters"))
            || (name != "PATTERN_ANALYZER" && object.contains_key("patterns"))
        {
            return Err("invalid analyzer option".into());
        }
        let mut delimiters: Vec<String> = DELIMS.chars().map(|c| c.to_string()).collect();
        delimiters.extend(
            [
                "%21", "%26", "%2526", "%3B", "%3b", "%7C", "%7c", "%20", "%2B", "%2b", "%3D",
                "%3d", "%2520", "%5D", "%5d", "%5B", "%5b", "%3A", "%3a", "%0A", "%0a", "%2C",
                "%2c", "%28", "%29",
            ]
            .iter()
            .map(|s| s.to_string()),
        );
        if let Some(value) = object.get("delimiters") {
            delimiters = value
                .as_array()
                .ok_or("invalid delimiters")?
                .iter()
                .map(|v| {
                    v.as_str()
                        .filter(|s| !s.is_empty() && s.len() <= 16 && s.is_ascii())
                        .map(str::to_owned)
                        .ok_or("invalid delimiter")
                })
                .collect::<Result<_, _>>()?;
        }
        delimiters.sort_by_key(|s| std::cmp::Reverse(s.len()));
        let pattern = if name == "PATTERN_ANALYZER" {
            let pattern = match object.get("patterns") {
                Some(v) => {
                    let v = v
                        .as_array()
                        .filter(|a| a.len() == 1)
                        .ok_or("invalid patterns")?;
                    v[0].as_str().ok_or("invalid pattern")?
                }
                None => r"(?-u:\b\w{2,}\b)",
            };
            Some(
                regex::RegexBuilder::new(pattern)
                    .size_limit(1_000_000)
                    .build()?,
            )
        } else {
            None
        };
        let filters = match object.get("token_filters") {
            Some(v) => v.as_array().ok_or("invalid token filters")?.clone(),
            None if name != "NO_OP_ANALYZER" => {
                vec![serde_json::json!({"normalizer":{"mode":"LOWER"}})]
            }
            None => vec![],
        };
        for f in &filters {
            let map = f
                .as_object()
                .filter(|m| m.len() == 1)
                .ok_or("invalid token filter")?;
            if let Some(v) = map.get("stop_words") {
                if v.as_array()
                    .is_none_or(|a| a.is_empty() || a.iter().any(|x| !x.is_string()))
                {
                    return Err("invalid stop words".into());
                }
            } else if let Some(v) = map.get("normalizer") {
                let spec = v.as_object().ok_or("invalid normalizer")?;
                if spec.keys().any(|key| {
                    !matches!(
                        key.as_str(),
                        "mode" | "icu_normalize_mode" | "icu_case_folding"
                    )
                }) || (v["mode"] != "ICU_NORMALIZE"
                    && (spec.contains_key("icu_normalize_mode")
                        || spec.contains_key("icu_case_folding")))
                    || spec
                        .get("icu_case_folding")
                        .is_some_and(|value| !value.is_boolean())
                {
                    return Err("invalid normalizer".into());
                }
                if !matches!(
                    v["mode"].as_str(),
                    Some("NONE" | "LOWER" | "UNICODE_LOWER" | "ICU_NORMALIZE")
                ) {
                    return Err("invalid normalizer".into());
                }
                if v["mode"] == "ICU_NORMALIZE"
                    && !matches!(
                        v["icu_normalize_mode"].as_str().unwrap_or("NFKC"),
                        "NFC" | "NFD" | "NFKC" | "NFKD"
                    )
                {
                    return Err("invalid normalize mode".into());
                }
            } else {
                return Err("invalid token filter".into());
            }
        }
        Ok(Self {
            name,
            delimiters,
            pattern,
            filters,
        })
    }
    fn tokens(&self, text: &str) -> Vec<String> {
        let mut words: Vec<String> = if self.name == "NO_OP_ANALYZER" {
            vec![text.to_owned()]
        } else if let Some(pattern) = &self.pattern {
            pattern
                .find_iter(text)
                .filter(|m| !m.is_empty())
                .map(|m| m.as_str().to_owned())
                .collect()
        } else {
            let mut words = Vec::new();
            let mut start = 0;
            let mut at = 0;
            while at < text.len() {
                if let Some(delim) = self
                    .delimiters
                    .iter()
                    .find(|d| text[at..].starts_with(d.as_str()))
                {
                    if start < at {
                        words.push(text[start..at].to_owned());
                    }
                    at += delim.len();
                    start = at;
                } else {
                    at += text[at..].chars().next().unwrap().len_utf8();
                }
            }
            if start < at {
                words.push(text[start..].to_owned());
            }
            words
        };
        for filter in &self.filters {
            if let Some(stop) = filter["stop_words"].as_array() {
                words.retain(|word| !stop.iter().any(|s| s.as_str() == Some(word)));
                continue;
            }
            let norm = &filter["normalizer"];
            for word in &mut words {
                *word = match norm["mode"].as_str().unwrap_or("") {
                    "NONE" => word.clone(),
                    "LOWER" => word.to_ascii_lowercase(),
                    "UNICODE_LOWER" => word.to_lowercase(),
                    "ICU_NORMALIZE" => {
                        let normalized: String =
                            match norm["icu_normalize_mode"].as_str().unwrap_or("NFKC") {
                                "NFC" => word.nfc().collect(),
                                "NFD" => word.nfd().collect(),
                                "NFKD" => word.nfkd().collect(),
                                _ => word.nfkc().collect(),
                            };
                        if norm["icu_case_folding"].as_bool().unwrap_or(true) {
                            unicase::UniCase::new(normalized).to_folded_case()
                        } else {
                            normalized
                        }
                    }
                    _ => word.clone(),
                };
            }
        }
        words
    }
    fn exact(&self, text: &str, term: &str) -> bool {
        text.match_indices(term).any(|(i, _)| {
            let before = i == 0 || self.delimiters.iter().any(|d| text[..i].ends_with(d));
            let end = i + term.len();
            before
                && (end == text.len() || self.delimiters.iter().any(|d| text[end..].starts_with(d)))
        })
    }
}

pub(crate) fn validate_analyzer(name: &str, options: &str) -> Result<(), crate::Error> {
    Analyzer::new(name, options)
        .map(|_| ())
        .map_err(|_| crate::Error::Invalid("invalid search analyzer options".into()))
}

#[derive(Clone, PartialEq, Eq, Copy)]
enum Kind {
    Term,
    Phrase,
    Exact,
    Operator,
}
#[derive(Clone)]
enum Q {
    Term(String, Kind, Vec<String>),
    And(Box<Q>, Box<Q>),
    Or(Box<Q>, Box<Q>),
}
fn parse_query(query: &str) -> Result<Q, E> {
    let mut parts = Vec::<(String, Kind)>::new();
    let mut chars = query.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_whitespace() {
            continue;
        }
        if matches!(c, '(' | ')') {
            parts.push((c.to_string(), Kind::Operator));
            continue;
        }
        let quote = if matches!(c, '"' | '`') {
            Some(c)
        } else {
            None
        };
        let mut s = String::new();
        if quote.is_none() {
            if c == '\\' {
                s.push(chars.next().ok_or("invalid search escape")?);
            } else if "[]<>{}|!'*&?+/=-~^".contains(c) {
                return Err("invalid search query".into());
            } else {
                s.push(c);
            }
        }
        let mut closed = quote.is_none();
        while let Some(&next) = chars.peek() {
            if quote.is_none() && (next.is_whitespace() || matches!(next, '(' | ')')) {
                break;
            }
            chars.next();
            if Some(next) == quote {
                closed = true;
                break;
            }
            if next == '\\' {
                s.push(chars.next().ok_or("invalid search escape")?);
            } else {
                if quote.is_none() && "[]<>{}|!'*&?+/=:-~^\"`".contains(next) {
                    return Err("invalid search query".into());
                }
                s.push(next);
            }
        }
        if !closed || s.is_empty() {
            return Err("invalid search query".into());
        }
        let kind = if quote == Some('"') {
            Kind::Phrase
        } else if quote == Some('`') {
            Kind::Exact
        } else if matches!(s.as_str(), "AND" | "OR") {
            Kind::Operator
        } else if matches!(s.as_str(), "NOT" | "IN" | "NEAR") {
            return Err("invalid search query".into());
        } else {
            Kind::Term
        };
        parts.push((s, kind));
        if parts.len() > 256 {
            return Err("search query too large".into());
        }
    }
    fn atom(p: &[(String, Kind)], i: &mut usize, depth: usize) -> Result<Q, E> {
        if depth > 64 {
            return Err("search query too deep".into());
        }
        let (s, k) = p.get(*i).ok_or("invalid search query")?;
        *i += 1;
        if *k == Kind::Operator && s == "(" {
            let q = or(p, i, depth + 1)?;
            if p.get(*i).is_none_or(|(s, _)| s != ")") {
                return Err("invalid search query".into());
            }
            *i += 1;
            Ok(q)
        } else if *k != Kind::Operator {
            Ok(Q::Term(s.clone(), *k, Vec::new()))
        } else {
            Err("invalid search query".into())
        }
    }
    fn and(p: &[(String, Kind)], i: &mut usize, d: usize) -> Result<Q, E> {
        let mut q = atom(p, i, d)?;
        while let Some((s, k)) = p.get(*i) {
            if *k == Kind::Operator && (s == ")" || s == "OR") {
                break;
            }
            if *k == Kind::Operator && s == "AND" {
                *i += 1;
            }
            q = Q::And(Box::new(q), Box::new(atom(p, i, d)?));
        }
        Ok(q)
    }
    fn or(p: &[(String, Kind)], i: &mut usize, d: usize) -> Result<Q, E> {
        let mut q = and(p, i, d)?;
        while p
            .get(*i)
            .is_some_and(|(s, k)| *k == Kind::Operator && s == "OR")
        {
            *i += 1;
            q = Q::Or(Box::new(q), Box::new(and(p, i, d)?));
        }
        Ok(q)
    }
    let mut index = 0;
    let result = or(&parts, &mut index, 0)?;
    if index != parts.len() {
        return Err("invalid search query".into());
    }
    Ok(result)
}
fn compile(q: &mut Q, analyzer: &Analyzer) -> Result<(), E> {
    match q {
        Q::And(a, b) | Q::Or(a, b) => {
            compile(a, analyzer)?;
            compile(b, analyzer)?;
        }
        Q::Term(term, kind, wanted) if *kind != Kind::Exact || analyzer.name != "LOG_ANALYZER" => {
            *wanted = analyzer.tokens(term);
            if wanted.is_empty() {
                return Err("search query has no tokens".into());
            }
        }
        _ => {}
    }
    Ok(())
}
fn evaluate(q: &Q, text: &str, data: &[String], analyzer: &Analyzer) -> bool {
    match q {
        Q::And(a, b) => evaluate(a, text, data, analyzer) && evaluate(b, text, data, analyzer),
        Q::Or(a, b) => evaluate(a, text, data, analyzer) || evaluate(b, text, data, analyzer),
        Q::Term(term, Kind::Exact, _) if analyzer.name == "LOG_ANALYZER" => {
            analyzer.exact(text, term)
        }
        Q::Term(_, Kind::Phrase, wanted) => data.windows(wanted.len()).any(|w| w == wanted),
        Q::Term(_, _, wanted) => wanted.iter().all(|w| data.contains(w)),
    }
}
fn collect<'a>(
    value: &'a Value,
    strings: &mut Vec<&'a str>,
    null: &mut bool,
    json: bool,
    scope: &str,
) {
    match value {
        Value::String(s) if !json || scope != "JSON_KEYS" => strings.push(s),
        Value::Null if !json => *null = true,
        Value::Array(a) => {
            for v in a {
                collect(v, strings, null, json, scope);
            }
        }
        Value::Object(o) => {
            for (k, v) in o {
                if json && scope != "JSON_VALUES" {
                    strings.push(k);
                }
                collect(v, strings, null, json, scope);
            }
        }
        _ => {}
    }
}
struct Analyze;
impl VArrowScalar for Analyze {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Utf8, DataType::Utf8, DataType::Utf8],
            DataType::Utf8,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, E> {
        let text = input
            .column(0)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let name = input
            .column(1)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let options = input
            .column(2)
            .as_any()
            .downcast_ref::<StringArray>()
            .unwrap();
        let mut output = Vec::with_capacity(input.num_rows());
        let mut cached: Option<(String, String, Analyzer)> = None;
        for i in 0..input.num_rows() {
            if text.is_null(i) || name.is_null(i) || options.is_null(i) {
                output.push(None);
            } else {
                if cached
                    .as_ref()
                    .is_none_or(|(n, o, _)| n != name.value(i) || o != options.value(i))
                {
                    cached = Some((
                        name.value(i).to_owned(),
                        options.value(i).to_owned(),
                        Analyzer::new(name.value(i), options.value(i))?,
                    ));
                }
                let a = &cached.as_ref().unwrap().2;
                output.push(Some(serde_json::to_string(&a.tokens(text.value(i)))?));
            }
        }
        Ok(Arc::new(StringArray::from(output)))
    }
}
struct Search;
impl VArrowScalar for Search {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![
                DataType::Utf8,
                DataType::Utf8,
                DataType::Utf8,
                DataType::Utf8,
                DataType::Utf8,
                DataType::Utf8,
                DataType::Utf8,
                DataType::Utf8,
            ],
            DataType::Boolean,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, E> {
        let cols: Vec<_> = input
            .columns()
            .iter()
            .map(|c| c.as_any().downcast_ref::<StringArray>().unwrap())
            .collect();
        let mut output = Vec::with_capacity(input.num_rows());
        let mut cached: Option<(String, String, String, Analyzer, Q)> = None;
        for i in 0..input.num_rows() {
            if cols[6].value(i) == "true" {
                return Err("search query must not be NULL".into());
            }
            if cols[2].is_null(i) || cols[3].is_null(i) {
                return Err("invalid analyzer".into());
            }
            let query = cols[1].value(i);
            if cached.as_ref().is_none_or(|(n, o, q, _, _)| {
                n != cols[2].value(i) || o != cols[3].value(i) || q != query
            }) {
                let analyzer = Analyzer::new(cols[2].value(i), cols[3].value(i))?;
                let mut q = if analyzer.name == "NO_OP_ANALYZER" {
                    Q::Term(query.to_owned(), Kind::Term, Vec::new())
                } else {
                    parse_query(query)?
                };
                compile(&mut q, &analyzer)?;
                cached = Some((
                    cols[2].value(i).to_owned(),
                    cols[3].value(i).to_owned(),
                    query.to_owned(),
                    analyzer,
                    q,
                ));
            }
            let (_, _, _, analyzer, q) = cached.as_ref().unwrap();
            if cols[4].is_null(i)
                || !matches!(
                    cols[4].value(i),
                    "JSON_VALUES" | "JSON_KEYS" | "JSON_KEYS_AND_VALUES"
                )
            {
                return Err("invalid JSON scope".into());
            }
            if cols[7].value(i) == "true" {
                output.push(None);
                continue;
            }
            let v: Value = serde_json::from_str(cols[0].value(i))?;
            let mut strings = Vec::new();
            let mut null = false;
            collect(
                &v,
                &mut strings,
                &mut null,
                cols[5].value(i).eq_ignore_ascii_case("JSON"),
                cols[4].value(i),
            );
            let mut found = false;
            for text in strings {
                if evaluate(q, text, &analyzer.tokens(text), analyzer) {
                    found = true;
                    break;
                }
            }
            output.push(if found {
                Some(true)
            } else if null {
                None
            } else {
                Some(false)
            });
        }
        Ok(Arc::new(BooleanArray::from(output)))
    }
}
pub(crate) fn install(db: &duckdb::Connection) -> duckdb::Result<()> {
    db.register_scalar_function::<Analyze>("bq_text_analyze")?;
    db.register_scalar_function::<Search>("bq_search")
}
