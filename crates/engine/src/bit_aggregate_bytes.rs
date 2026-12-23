use crate::aggregate::{Aggregate, Output, Registration, Type, Value};

#[derive(Default)]
struct BitAggregate<const KIND: u8> {
    value: Option<Vec<u8>>,
    pad: Option<bool>,
}

impl<const KIND: u8> BitAggregate<KIND> {
    fn add(&mut self, value: &[u8], pad: bool) -> Result<(), &'static str> {
        if value.len() > 64 * 1024 * 1024 {
            return Err("aggregate value exceeds size limit");
        }
        let Some(current) = &mut self.value else {
            self.value = Some(value.to_vec());
            return Ok(());
        };
        if !pad && current.len() != value.len() {
            return Err("bitwise aggregate inputs have different lengths");
        }
        let old_len = current.len();
        current.resize(old_len.max(value.len()), 0);
        for (index, byte) in current.iter_mut().enumerate() {
            let other = value.get(index).copied().unwrap_or(0);
            *byte = match KIND {
                0 => *byte & other,
                1 => *byte | other,
                _ => *byte ^ other,
            };
        }
        Ok(())
    }
}

impl<const KIND: u8> Aggregate for BitAggregate<KIND> {
    fn update(&mut self, args: &[Value<'_>]) -> Result<(), &'static str> {
        let [value, mode] = args else {
            return Err("invalid bitwise aggregate arguments");
        };
        let pad = match mode {
            Value::String(mode) if mode.eq_ignore_ascii_case("PAD") => true,
            Value::String(mode) if mode.eq_ignore_ascii_case("STRICT") => false,
            _ => return Err("invalid bitwise aggregate mode"),
        };
        if self.pad.is_some_and(|previous| previous != pad) {
            return Err("bitwise aggregate mode must be constant");
        }
        self.pad = Some(pad);
        match value {
            Value::Bytes(value) => self.add(value, pad),
            Value::Null => Ok(()),
            _ => Err("invalid bitwise aggregate input"),
        }
    }

    fn combine(&mut self, other: &Self) -> Result<(), &'static str> {
        if let Some(pad) = other.pad {
            if self.pad.is_some_and(|previous| previous != pad) {
                return Err("bitwise aggregate mode must be constant");
            }
            self.pad = Some(pad);
            if let Some(value) = &other.value {
                self.add(value, pad)?;
            }
        }
        Ok(())
    }

    fn finalize(&mut self) -> Result<Option<Output>, &'static str> {
        Ok(self.value.take().map(Output::Bytes))
    }
}

pub(crate) unsafe fn install(connection: duckdb::ffi::duckdb_connection) -> crate::Result<()> {
    for (kind, name) in [
        "bq_bit_and_bytes_mode",
        "bq_bit_or_bytes_mode",
        "bq_bit_xor_bytes_mode",
    ]
    .into_iter()
    .enumerate()
    {
        let mut function = Registration::new(name)?;
        match kind {
            0 => function.add::<BitAggregate<0>>(&[Type::Bytes, Type::String], Type::Bytes)?,
            1 => function.add::<BitAggregate<1>>(&[Type::Bytes, Type::String], Type::Bytes)?,
            _ => function.add::<BitAggregate<2>>(&[Type::Bytes, Type::String], Type::Bytes)?,
        }
        unsafe { function.install(connection)? };
    }
    Ok(())
}
