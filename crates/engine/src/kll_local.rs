use datasketches::{common::SearchCriteria, kll::KllSketch};

pub(crate) const TAG: &[u8] = b"\xffBQ-LOCAL-KLL\0\x01";
const MAX_BYTES: usize = 2 * 1024 * 1024;

#[derive(Clone)]
pub(crate) struct LocalSketch {
    floating: bool,
    sketch: KllSketch<i64>,
}

impl LocalSketch {
    pub(crate) fn new(floating: bool, precision: i64) -> Result<Self, &'static str> {
        if !(1..=100_000).contains(&precision) {
            return Err("invalid KLL precision");
        }
        // DataSketches publishes a 99% rank-error estimate of 2.296 / k^0.9723.
        let k = ((2.296 * precision as f64).powf(1.0 / 0.9723).ceil() as u64).max(8);
        if k > u16::MAX as u64 {
            return Err("KLL precision exceeds local sketch limit");
        }
        Ok(Self {
            floating,
            sketch: KllSketch::new(k as u16).map_err(|_| "invalid KLL precision")?,
        })
    }

    pub(crate) fn add(&mut self, value: i64, weight: i64) -> Result<(), &'static str> {
        if !(1..=2_147_483_647).contains(&weight)
            || self
                .sketch
                .total_weight()
                .checked_add(weight as u64)
                .is_none()
        {
            return Err("invalid KLL weight");
        }
        self.sketch.update_with_weight(value, weight as u64);
        Ok(())
    }

    pub(crate) fn merge(&mut self, other: &Self) -> Result<(), &'static str> {
        if self.floating != other.floating {
            return Err("KLL sketch type mismatch");
        }
        if self
            .sketch
            .total_weight()
            .checked_add(other.sketch.total_weight())
            .is_none()
        {
            return Err("KLL weight overflow");
        }
        self.sketch.merge(&other.sketch);
        Ok(())
    }

    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut bytes = Vec::from(TAG);
        bytes.push(u8::from(self.floating));
        bytes.extend(self.sketch.serialize());
        bytes
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, &'static str> {
        if bytes.len() > MAX_BYTES {
            return Err("KLL sketch exceeds size limit");
        }
        let bytes = bytes.strip_prefix(TAG).ok_or("incompatible KLL sketch")?;
        let (&kind, bytes) = bytes.split_first().ok_or("invalid KLL sketch")?;
        if kind > 1 {
            return Err("invalid KLL sketch");
        }
        let sketch = std::panic::catch_unwind(|| KllSketch::deserialize(bytes))
            .map_err(|_| "invalid KLL sketch")?
            .map_err(|_| "invalid KLL sketch")?;
        Ok(Self {
            floating: kind == 1,
            sketch,
        })
    }

    pub(crate) fn point(&self, phi: f64) -> Result<i64, &'static str> {
        self.sketch
            .quantile(phi, SearchCriteria::Inclusive)
            .map_err(|_| "invalid KLL quantile")?
            .ok_or("empty KLL sketch")
    }

    pub(crate) fn quantiles(&self, count: usize) -> Result<Vec<i64>, &'static str> {
        let ranks: Vec<_> = (0..=count).map(|i| i as f64 / count as f64).collect();
        self.sketch
            .quantiles(&ranks, SearchCriteria::Inclusive)
            .map_err(|_| "invalid KLL quantile")?
            .ok_or("empty KLL sketch")
    }

    pub(crate) fn floating(&self) -> bool {
        self.floating
    }
}

pub(crate) fn float_key(value: f64) -> i64 {
    if value.is_nan() {
        return i64::MIN;
    }
    let value = if value == 0.0 { 0.0 } else { value };
    let bits = value.to_bits() as i64;
    bits ^ (((bits >> 63) as u64 >> 1) as i64)
}

pub(crate) fn key_float(key: i64) -> f64 {
    if key == i64::MIN {
        return f64::NAN;
    }
    f64::from_bits((key ^ (((key >> 63) as u64 >> 1) as i64)) as u64)
}

#[derive(Default)]
pub(crate) struct Init<const FLOATING: bool> {
    sketch: Option<LocalSketch>,
    precision: Option<i64>,
}

impl<const FLOATING: bool> crate::aggregate::Aggregate for Init<FLOATING> {
    fn input_budget() -> Option<usize> {
        Some(256 * 1024 * 1024)
    }

    fn additional_work(args: &[crate::aggregate::Value<'_>]) -> Result<usize, &'static str> {
        use crate::aggregate::Value;
        if matches!(args.first(), Some(Value::Null)) {
            return Ok(0);
        }
        let weight = match args.get(2) {
            None => 1,
            Some(Value::Int(value)) => *value,
            _ => return Err("invalid KLL weight"),
        };
        if !(1..=2_147_483_647).contains(&weight) {
            return Err("invalid KLL weight");
        }
        Ok((weight as usize).min(u16::MAX as usize) * std::mem::size_of::<i64>())
    }

    fn update(&mut self, args: &[crate::aggregate::Value<'_>]) -> Result<(), &'static str> {
        use crate::aggregate::Value;
        let value = match args.first() {
            Some(Value::Null) => return Ok(()),
            Some(Value::Int(value)) if !FLOATING => *value,
            Some(Value::Float(value)) if FLOATING => float_key(*value),
            _ => return Err("invalid KLL input type"),
        };
        let precision = match args.get(1) {
            None => 1000,
            Some(Value::Int(value)) => *value,
            _ => return Err("invalid KLL precision"),
        };
        let weight = match args.get(2) {
            None => 1,
            Some(Value::Int(value)) => *value,
            _ => return Err("invalid KLL weight"),
        };
        if let Some(old) = self.precision {
            if old != precision {
                return Err("KLL precision must be constant");
            }
        } else {
            self.sketch = Some(LocalSketch::new(FLOATING, precision)?);
            self.precision = Some(precision);
        }
        self.sketch.as_mut().unwrap().add(value, weight)
    }

    fn combine(&mut self, other: &Self) -> Result<(), &'static str> {
        if let Some(sketch) = &other.sketch {
            if let Some(own) = &mut self.sketch {
                if self.precision != other.precision {
                    return Err("KLL precision must be constant");
                }
                own.merge(sketch)?;
            } else {
                self.sketch = Some(sketch.clone());
                self.precision = other.precision;
            }
        }
        Ok(())
    }

    fn finalize(&mut self) -> Result<Option<crate::aggregate::Output>, &'static str> {
        Ok(self
            .sketch
            .as_ref()
            .map(|sketch| crate::aggregate::Output::Bytes(sketch.encode())))
    }
}

#[derive(Default)]
pub(crate) struct Merge {
    sketch: Option<LocalSketch>,
}
impl crate::aggregate::Aggregate for Merge {
    fn input_budget() -> Option<usize> {
        Some(256 * 1024 * 1024)
    }
    fn update(&mut self, args: &[crate::aggregate::Value<'_>]) -> Result<(), &'static str> {
        use crate::aggregate::Value;
        let bytes = match args.first() {
            Some(Value::Null) => return Ok(()),
            Some(Value::Bytes(bytes)) => *bytes,
            _ => return Err("invalid KLL input type"),
        };
        let incoming = LocalSketch::decode(bytes)?;
        if let Some(sketch) = &mut self.sketch {
            sketch.merge(&incoming)?;
        } else {
            self.sketch = Some(incoming);
        }
        Ok(())
    }
    fn combine(&mut self, other: &Self) -> Result<(), &'static str> {
        if let Some(incoming) = &other.sketch {
            if let Some(sketch) = &mut self.sketch {
                sketch.merge(incoming)?;
            } else {
                self.sketch = Some(incoming.clone());
            }
        }
        Ok(())
    }
    fn finalize(&mut self) -> Result<Option<crate::aggregate::Output>, &'static str> {
        Ok(self
            .sketch
            .as_ref()
            .map(|sketch| crate::aggregate::Output::Bytes(sketch.encode())))
    }
}

pub(crate) unsafe fn install(connection: duckdb::ffi::duckdb_connection) -> crate::Result<()> {
    use crate::aggregate::{Registration, Type};
    for (name, floating) in [("bq_kll_init_int64", false), ("bq_kll_init_float64", true)] {
        let mut registration = Registration::new(name)?;
        if floating {
            registration.add::<Init<true>>(&[Type::Float], Type::Bytes)?;
            registration.add::<Init<true>>(&[Type::Float, Type::Int], Type::Bytes)?;
            registration.add::<Init<true>>(&[Type::Float, Type::Int, Type::Int], Type::Bytes)?;
        } else {
            registration.add::<Init<false>>(&[Type::Int], Type::Bytes)?;
            registration.add::<Init<false>>(&[Type::Int, Type::Int], Type::Bytes)?;
            registration.add::<Init<false>>(&[Type::Int, Type::Int, Type::Int], Type::Bytes)?;
        }
        unsafe {
            registration.install(connection)?;
        }
    }
    let mut merge = Registration::new("bq_kll_merge_partial")?;
    merge.add::<Merge>(&[Type::Bytes], Type::Bytes)?;
    unsafe {
        merge.install(connection)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_roundtrip_weight_and_merge() {
        let mut a = LocalSketch::new(false, 1000).unwrap();
        let mut b = LocalSketch::new(false, 1000).unwrap();
        a.add(1, 3).unwrap();
        b.add(9, 1).unwrap();
        a.merge(&b).unwrap();
        let a = LocalSketch::decode(&a.encode()).unwrap();
        assert_eq!(a.point(0.5).unwrap(), 1);
        assert_eq!(a.point(1.0).unwrap(), 9);
        assert!(LocalSketch::decode(b"invalid").is_err());
        assert!(LocalSketch::new(false, 100_000).is_err());
    }
    #[test]
    fn corrupt_and_oversized_local_sketches_are_bounded() {
        let mut sketch = LocalSketch::new(false, 1000).unwrap();
        for x in 0..50 {
            sketch.add(x, 1).unwrap();
        }
        let original = sketch.encode();
        for i in 0..original.len() {
            for byte in [0, 127, 128, 255] {
                let mut input = original.clone();
                input[i] = byte;
                assert!(std::panic::catch_unwind(|| LocalSketch::decode(&input)).is_ok());
            }
        }
        let mut oversized = original;
        oversized.resize(MAX_BYTES + 1, 0);
        assert!(LocalSketch::decode(&oversized).is_err());
        assert!(LocalSketch::new(false, 20993).is_ok());
        assert!(LocalSketch::new(false, 20994).is_err());
    }
    #[test]
    fn float_order_and_roundtrip() {
        let values = [f64::NAN, f64::NEG_INFINITY, -1.0, -0.0, 1.0, f64::INFINITY];
        assert!(values.windows(2).all(|w| float_key(w[0]) < float_key(w[1])));
        assert_eq!(float_key(-0.0), float_key(0.0));
        for v in values {
            let result = key_float(float_key(v));
            assert!(result == v || result.is_nan() && v.is_nan());
        }
    }
}
