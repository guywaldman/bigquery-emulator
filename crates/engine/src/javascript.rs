use std::{
    error::Error,
    sync::Arc,
    time::{Duration, Instant},
};

use duckdb::{
    arrow::{
        array::{Array, StringArray},
        datatypes::DataType,
        record_batch::RecordBatch,
    },
    vscalar::arrow::{ArrowFunctionSignature, VArrowScalar},
};
use rquickjs::{Context, Runtime, Value};

const MAX_SOURCE: usize = 16 * 1024;
const MAX_VALUE: usize = 256 * 1024;
const MAX_BATCH: usize = 8 * MAX_VALUE;
struct Evaluate;

fn runtime(deadline: Instant) -> rquickjs::Result<Runtime> {
    let runtime = Runtime::new()?;
    runtime.set_memory_limit(32 * 1024 * 1024);
    runtime.set_max_stack_size(512 * 1024);
    runtime.set_interrupt_handler(Some(Box::new(move || Instant::now() >= deadline)));
    Ok(runtime)
}

impl VArrowScalar for Evaluate {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![DataType::Utf8; 2],
            DataType::Utf8,
        )]
    }
    fn invoke(_: &(), input: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let source = input
            .column(0)
            .as_any()
            .downcast_ref::<StringArray>()
            .ok_or("Invalid JavaScript source")?;
        let arguments = input
            .column(1)
            .as_any()
            .downcast_ref::<StringArray>()
            .ok_or("Invalid JavaScript arguments")?;
        let batch_start = Instant::now();
        let mut size = 0usize;
        let mut result = Vec::with_capacity(input.num_rows());
        for row in 0..input.num_rows() {
            if source.is_null(row) || arguments.is_null(row) {
                result.push(None);
                continue;
            }
            let source = source.value(row);
            let arguments = arguments.value(row);
            if source.len() > MAX_SOURCE
                || arguments.len() > MAX_VALUE
                || batch_start.elapsed() > Duration::from_secs(1)
            {
                return Err("JavaScript resource limit exceeded".into());
            }
            let deadline = (Instant::now() + Duration::from_millis(100))
                .min(batch_start + Duration::from_secs(1));
            let runtime = runtime(deadline).map_err(|_| "JavaScript runtime unavailable")?;
            let context = Context::full(&runtime).map_err(|_| "JavaScript runtime unavailable")?;
            let args = serde_json::to_string(arguments)?;
            let script = format!(
                "(function(){{const __parse=JSON.parse, __stringify=JSON.stringify, __finite=Number.isFinite;const __args=__parse({args});const __result=({source})(...__args);return __stringify(__result === undefined ? null : __result, function(k,v) {{ if (typeof v === 'number' && !__finite(v)) throw new Error('non-finite result'); return v; }});}})()"
            );
            let value = context
                .with(|ctx| -> rquickjs::Result<String> {
                    let value: Value = ctx.eval(script)?;
                    value
                        .as_string()
                        .ok_or(rquickjs::Error::Exception)?
                        .to_string()
                })
                .map_err(|_| "JavaScript execution failed")?;
            if value.len() > MAX_VALUE {
                return Err("JavaScript result exceeds size limit".into());
            }
            size = size.saturating_add(value.len());
            if size > MAX_BATCH {
                return Err("JavaScript results exceed batch size limit".into());
            }
            result.push(Some(value));
        }
        Ok(Arc::new(StringArray::from(result)))
    }
}

pub(crate) fn install(db: &duckdb::Connection) -> duckdb::Result<()> {
    db.register_scalar_function::<Evaluate>("bq_js_eval")
}

pub(crate) fn routine(
    p: &str,
    d: &str,
    name: &str,
    value: &serde_json::Value,
    libraries: &str,
    replace: bool,
) -> crate::Result<String> {
    use googlesql::{ident, tbl};
    use serde_json::Value;
    fn sql_type(value: &Value, input: bool, array: bool) -> crate::Result<String> {
        let invalid = || crate::Error::Invalid("Unsupported JavaScript routine type".into());
        Ok(match value["typeKind"].as_str().ok_or_else(invalid)? {
            "FLOAT64" => "DOUBLE".into(),
            "BOOL" => "BOOLEAN".into(),
            "STRING" => "VARCHAR".into(),
            "INT64" if !input => "BIGINT".into(),
            "ARRAY" if !array => {
                format!("{}[]", sql_type(&value["arrayElementType"], input, true)?)
            }
            _ => return Err(invalid()),
        })
    }
    fn valid_name(name: &str) -> bool {
        let mut bytes = name.bytes();
        bytes
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == b'_' || c == b'$')
            && bytes.all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'$')
    }
    if value["routineType"].as_str().unwrap_or("SCALAR_FUNCTION") != "SCALAR_FUNCTION" {
        return Err(crate::Error::Invalid(
            "JavaScript routines must be scalar".into(),
        ));
    }
    let body = value["definitionBody"]
        .as_str()
        .ok_or_else(|| crate::Error::Invalid("missing definitionBody".into()))?;
    if body.len().saturating_add(libraries.len()) > MAX_SOURCE {
        return Err(crate::Error::Invalid(
            "JavaScript source exceeds size limit".into(),
        ));
    }
    let mut names = Vec::new();
    let mut values = Vec::new();
    for arg in value["arguments"].as_array().into_iter().flatten() {
        let name = arg["name"]
            .as_str()
            .filter(|n| valid_name(n))
            .ok_or_else(|| crate::Error::Invalid("Invalid JavaScript parameter name".into()))?;
        let typ = sql_type(&arg["dataType"], true, false)?;
        if names.iter().any(|n: &String| n.eq_ignore_ascii_case(name)) {
            return Err(crate::Error::Invalid(
                "Duplicate JavaScript parameter".into(),
            ));
        }
        names.push(name.to_owned());
        values.push(format!("CAST({} AS {typ})", ident(name)));
    }
    let return_type = sql_type(&value["returnType"], false, false)?;
    let source = format!(
        "(function(){{{libraries}\nreturn function({}){{{body}\n}};}})()",
        names.join(",")
    );
    if source.len() > MAX_SOURCE {
        return Err(crate::Error::Invalid(
            "JavaScript source exceeds size limit".into(),
        ));
    }
    let runtime = runtime(Instant::now() + Duration::from_millis(100))
        .map_err(|_| crate::Error::Internal("JavaScript runtime unavailable".into()))?;
    let context = Context::full(&runtime)
        .map_err(|_| crate::Error::Internal("JavaScript runtime unavailable".into()))?;
    context
        .with(|ctx| {
            ctx.eval::<rquickjs::Value, _>(format!("(function(){{return {source};}})"))
                .map(|_| ())
        })
        .map_err(|_| crate::Error::Invalid("Invalid JavaScript routine".into()))?;
    let source = format!("'{}'", source.replace('\'', "''"));
    let eval = format!(
        "bq_js_eval({source}, CAST(json_array({}) AS VARCHAR))",
        values.join(",")
    );
    let result = if return_type == "VARCHAR" {
        format!("json_extract_string(CAST({eval} AS JSON), '$')")
    } else {
        format!("CAST(CAST({eval} AS JSON) AS {return_type})")
    };
    Ok(format!(
        "CREATE {}MACRO {}({}) AS ({result})",
        if replace { "OR REPLACE " } else { "" },
        tbl(p, d, name),
        names
            .iter()
            .map(|name| ident(name))
            .collect::<Vec<_>>()
            .join(",")
    ))
}
