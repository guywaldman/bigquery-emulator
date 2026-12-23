use crate::aggregate::{Aggregate, Output, Registration, Type, Value};

#[derive(Default)]
struct CountHaving<const MAX: bool> {
    key: Option<Vec<u8>>,
    count: i64,
    nan: bool,
}

impl<const MAX: bool> CountHaving<MAX> {
    fn add(&mut self, key: &[u8], count: i64) -> Result<(), &'static str> {
        if key.len() > 1_048_576 {
            return Err("aggregate key exceeds size limit");
        }
        match self.key.as_deref().map(|old| key.cmp(old)) {
            None => {
                self.key = Some(key.to_vec());
                self.count = count;
            }
            Some(order) if (MAX && order.is_gt()) || (!MAX && order.is_lt()) => {
                self.key = Some(key.to_vec());
                self.count = count;
            }
            Some(order) if order.is_eq() => {
                self.count = self
                    .count
                    .checked_add(count)
                    .ok_or("aggregate count overflow")?;
            }
            _ => {}
        }
        Ok(())
    }
}

impl<const MAX: bool> Aggregate for CountHaving<MAX> {
    fn input_budget() -> Option<usize> {
        Some(64 * 1024 * 1024)
    }
    fn update(&mut self, args: &[Value<'_>]) -> Result<(), &'static str> {
        let [key, Value::Int(included), Value::Int(nan)] = args else {
            return Err("invalid aggregate input");
        };
        self.nan |= *nan != 0;
        if let Value::Bytes(key) = key {
            self.add(key, *included)?;
        }
        Ok(())
    }
    fn combine(&mut self, other: &Self) -> Result<(), &'static str> {
        self.nan |= other.nan;
        if let Some(key) = &other.key {
            self.add(key, other.count)?;
        }
        Ok(())
    }
    fn finalize(&mut self) -> Result<Option<Output>, &'static str> {
        Ok(Some(Output::Int(if self.nan { 0 } else { self.count })))
    }
}

#[derive(Default)]
struct DistinctHaving<const MAX: bool> {
    key: Option<Vec<u8>>,
    values: std::collections::HashSet<Vec<u8>>,
    bytes: usize,
    nan: bool,
}

impl<const MAX: bool> DistinctHaving<MAX> {
    fn add(
        &mut self,
        key: &[u8],
        values: impl IntoIterator<Item = Vec<u8>>,
    ) -> Result<(), &'static str> {
        if key.len() > 1_048_576 {
            return Err("aggregate key exceeds size limit");
        }
        match self.key.as_deref().map(|old| key.cmp(old)) {
            None => self.key = Some(key.to_vec()),
            Some(order) if (MAX && order.is_gt()) || (!MAX && order.is_lt()) => {
                self.key = Some(key.to_vec());
                self.values.clear();
                self.bytes = 0;
            }
            Some(order) if !order.is_eq() => return Ok(()),
            _ => {}
        }
        for value in values {
            if !self.values.contains(&value) {
                self.bytes = self
                    .bytes
                    .checked_add(value.len().saturating_add(64))
                    .ok_or("aggregate memory limit exceeded")?;
                if self.bytes > 64 * 1024 * 1024 {
                    return Err("aggregate memory limit exceeded");
                }
                self.values.insert(value);
            }
        }
        Ok(())
    }
}

impl<const MAX: bool> Aggregate for DistinctHaving<MAX> {
    fn input_budget() -> Option<usize> {
        Some(64 * 1024 * 1024)
    }
    fn update(&mut self, args: &[Value<'_>]) -> Result<(), &'static str> {
        let [key, value, Value::Int(nan)] = args else {
            return Err("invalid aggregate input");
        };
        self.nan |= *nan != 0;
        if let Value::Bytes(key) = key {
            let value = match value {
                Value::Bytes(value) => Some(value.to_vec()),
                Value::Null => None,
                _ => return Err("invalid aggregate input"),
            };
            self.add(key, value)?;
        }
        Ok(())
    }
    fn combine(&mut self, other: &Self) -> Result<(), &'static str> {
        self.nan |= other.nan;
        if let Some(key) = &other.key {
            self.add(key, other.values.iter().cloned())?;
        }
        Ok(())
    }
    fn finalize(&mut self) -> Result<Option<Output>, &'static str> {
        Ok(Some(Output::Int(if self.nan {
            0
        } else {
            i64::try_from(self.values.len()).map_err(|_| "aggregate count overflow")?
        })))
    }
}

pub(crate) unsafe fn install(connection: duckdb::ffi::duckdb_connection) -> crate::Result<()> {
    for (name, max) in [
        ("bq_count_having_min", false),
        ("bq_count_having_max", true),
    ] {
        let mut function = Registration::new(name)?;
        if max {
            function.add::<CountHaving<true>>(&[Type::Bytes, Type::Int, Type::Int], Type::Int)?;
        } else {
            function.add::<CountHaving<false>>(&[Type::Bytes, Type::Int, Type::Int], Type::Int)?;
        }
        unsafe {
            function.install(connection)?;
        }
    }
    for (name, max) in [
        ("bq_count_distinct_having_min", false),
        ("bq_count_distinct_having_max", true),
    ] {
        let mut function = Registration::new(name)?;
        if max {
            function
                .add::<DistinctHaving<true>>(&[Type::Bytes, Type::Bytes, Type::Int], Type::Int)?;
        } else {
            function
                .add::<DistinctHaving<false>>(&[Type::Bytes, Type::Bytes, Type::Int], Type::Int)?;
        }
        unsafe {
            function.install(connection)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_keeps_extrema_ties_and_nan() {
        let mut left = CountHaving::<true>::default();
        let mut right = CountHaving::<true>::default();
        left.add(b"a", 7).unwrap();
        left.add(b"b", 2).unwrap();
        right.add(b"b", 3).unwrap();
        left.combine(&right).unwrap();
        assert_eq!(left.count, 5);
        right.nan = true;
        left.combine(&right).unwrap();
        assert!(matches!(left.finalize().unwrap(), Some(Output::Int(0))));
    }

    #[test]
    fn distinct_merge_keeps_values_only_at_extreme_key() {
        let mut left = DistinctHaving::<true>::default();
        let mut right = DistinctHaving::<true>::default();
        left.add(b"a", [b"old".to_vec()]).unwrap();
        left.add(b"b", [b"one".to_vec(), b"one".to_vec()]).unwrap();
        right.add(b"b", [b"one".to_vec(), b"two".to_vec()]).unwrap();
        left.combine(&right).unwrap();
        assert!(matches!(left.finalize().unwrap(), Some(Output::Int(2))));
        right.nan = true;
        left.combine(&right).unwrap();
        assert!(matches!(left.finalize().unwrap(), Some(Output::Int(0))));
    }
}
