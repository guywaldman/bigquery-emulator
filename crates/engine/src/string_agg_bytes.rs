use crate::aggregate::{Aggregate, Output, Registration, Type, Value};

#[derive(Default)]
struct BytesAgg {
    result: Option<Vec<u8>>,
    separator: Option<Vec<u8>>,
    overflow: bool,
}

impl BytesAgg {
    fn append(&mut self, value: &[u8], separator: &[u8]) -> Result<(), &'static str> {
        if separator.len() > 10 * 1024 * 1024 {
            return Err("STRING_AGG separator exceeds size limit");
        }
        if self.separator.as_deref().is_some_and(|s| s != separator) {
            return Err("STRING_AGG separator must be constant");
        }
        let extra = value
            .len()
            .checked_add(if self.result.is_some() {
                separator.len()
            } else {
                0
            })
            .ok_or("STRING_AGG result exceeds size limit")?;
        let result = self.result.get_or_insert_with(Vec::new);
        if self.overflow
            || result
                .len()
                .checked_add(extra)
                .is_none_or(|n| n > 10 * 1024 * 1024)
        {
            self.overflow = true;
            if self.separator.is_none() {
                self.separator = Some(separator.to_vec());
            }
            return Ok(());
        }
        if self.separator.is_some() {
            result.extend_from_slice(separator);
        }
        result.extend_from_slice(value);
        if self.separator.is_none() {
            self.separator = Some(separator.to_vec());
        }
        Ok(())
    }
}

impl Aggregate for BytesAgg {
    fn update(&mut self, args: &[Value<'_>]) -> Result<(), &'static str> {
        let (value, separator) = match args {
            [Value::Bytes(value)] => (*value, &b","[..]),
            [Value::Bytes(value), Value::Bytes(separator)] => (*value, *separator),
            [Value::Bytes(_), Value::Null] => return Err("Illegal NULL separator in STRING_AGG"),
            [Value::Null] | [Value::Null, _] => return Ok(()),
            _ => return Err("invalid STRING_AGG arguments"),
        };
        self.append(value, separator)
    }

    fn combine(&mut self, other: &Self) -> Result<(), &'static str> {
        if let (Some(value), Some(separator)) = (&other.result, &other.separator) {
            self.append(value, separator)?;
            self.overflow |= other.overflow;
        }
        Ok(())
    }

    fn finalize(&mut self) -> Result<Option<Output>, &'static str> {
        if self.overflow {
            return Err("STRING_AGG result exceeds size limit");
        }
        Ok(self.result.clone().map(Output::Bytes))
    }
}

pub(crate) unsafe fn install(raw: duckdb::ffi::duckdb_connection) -> crate::Result<()> {
    let mut registration = Registration::new("bq_string_agg_bytes")?;
    registration.add::<BytesAgg>(&[Type::Bytes], Type::Bytes)?;
    registration.add::<BytesAgg>(&[Type::Bytes, Type::Bytes], Type::Bytes)?;
    unsafe { registration.install(raw) }
}
