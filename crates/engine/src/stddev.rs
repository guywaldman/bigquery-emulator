use crate::aggregate::{Aggregate, Output, Registration, Type, Value};

#[derive(Default)]
struct Stddev<const SAMPLE: bool> {
    count: u64,
    scale: f64,
    mean: f64,
    m2: f64,
    nonfinite: bool,
}

impl<const SAMPLE: bool> Aggregate for Stddev<SAMPLE> {
    fn update(&mut self, args: &[Value<'_>]) -> Result<(), &'static str> {
        let value = match args {
            [Value::Null] => return Ok(()),
            [Value::Float(value)] => *value,
            _ => return Err("invalid standard deviation input"),
        };
        self.count = self
            .count
            .checked_add(1)
            .ok_or("aggregate count overflow")?;
        if !value.is_finite() {
            self.nonfinite = true;
            return Ok(());
        }
        if self.nonfinite {
            return Ok(());
        }
        let scale = value.abs();
        if scale > self.scale {
            let ratio = self.scale / scale;
            self.mean *= ratio;
            self.m2 *= ratio * ratio;
            self.scale = scale;
        }
        let normalized = if self.scale == 0.0 {
            0.0
        } else {
            value / self.scale
        };
        let delta = normalized - self.mean;
        self.mean += delta / self.count as f64;
        self.m2 += delta * (normalized - self.mean);
        Ok(())
    }

    fn combine(&mut self, other: &Self) -> Result<(), &'static str> {
        if other.count == 0 {
            return Ok(());
        }
        if self.count == 0 {
            *self = Self {
                count: other.count,
                scale: other.scale,
                mean: other.mean,
                m2: other.m2,
                nonfinite: other.nonfinite,
            };
            return Ok(());
        }
        let total = self
            .count
            .checked_add(other.count)
            .ok_or("aggregate count overflow")?;
        if self.nonfinite || other.nonfinite {
            self.count = total;
            self.nonfinite = true;
            return Ok(());
        }
        let scale = self.scale.max(other.scale);
        if scale == 0.0 {
            self.count = total;
            return Ok(());
        }
        let left = self.scale / scale;
        let right = other.scale / scale;
        let mean_left = self.mean * left;
        let mean_right = other.mean * right;
        let delta = mean_right - mean_left;
        let fraction = other.count as f64 / total as f64;
        self.m2 = self.m2 * left * left
            + other.m2 * right * right
            + delta * delta * (self.count as f64 * fraction);
        self.mean = mean_left + delta * fraction;
        self.scale = scale;
        self.count = total;
        Ok(())
    }

    fn finalize(&mut self) -> Result<Option<Output>, &'static str> {
        if self.count < if SAMPLE { 2 } else { 1 } {
            return Ok(None);
        }
        if self.nonfinite {
            return Ok(Some(Output::Float(f64::NAN)));
        }
        let divisor = if SAMPLE { self.count - 1 } else { self.count };
        Ok(Some(Output::Float(
            (self.m2.max(0.0) / divisor as f64).sqrt() * self.scale,
        )))
    }
}

pub(crate) unsafe fn install(connection: duckdb::ffi::duckdb_connection) -> crate::Result<()> {
    let mut pop = Registration::new("bq_stddev_pop_float")?;
    pop.add::<Stddev<false>>(&[Type::Float], Type::Float)?;
    unsafe {
        pop.install(connection)?;
    }
    let mut sample = Registration::new("bq_stddev_samp_float")?;
    sample.add::<Stddev<true>>(&[Type::Float], Type::Float)?;
    unsafe {
        sample.install(connection)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combine_preserves_scaled_deviation_and_nulls() {
        let mut left = Stddev::<true>::default();
        let mut right = Stddev::<true>::default();
        left.update(&[Value::Float(1.0)]).unwrap();
        left.update(&[Value::Float(2.2e304)]).unwrap();
        right.update(&[Value::Null]).unwrap();
        right.update(&[Value::Float(-2.2e304)]).unwrap();
        left.combine(&right).unwrap();
        let Some(Output::Float(value)) = left.finalize().unwrap() else {
            panic!("expected FLOAT")
        };
        assert!((value / 2.2e304 - 1.0).abs() < 1e-14);
        right.update(&[Value::Float(f64::INFINITY)]).unwrap();
        left.combine(&right).unwrap();
        assert!(matches!(left.finalize().unwrap(), Some(Output::Float(value)) if value.is_nan()));
    }
}
