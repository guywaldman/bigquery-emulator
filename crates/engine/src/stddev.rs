use crate::aggregate::{Aggregate, Output, Registration, Type, Value};
use num_bigint::BigInt;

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

fn fixed_scale_squared() -> &'static BigInt {
    static SCALE: std::sync::OnceLock<BigInt> = std::sync::OnceLock::new();
    SCALE.get_or_init(|| BigInt::from(10u8).pow(76))
}

#[derive(Default)]
struct NumericStat<const SAMPLE: bool, const ROOT: bool> {
    count: u64,
    sum: BigInt,
    squares: BigInt,
}

impl<const SAMPLE: bool, const ROOT: bool> Aggregate for NumericStat<SAMPLE, ROOT> {
    fn update(&mut self, args: &[Value<'_>]) -> Result<(), &'static str> {
        let value = match args {
            [Value::Null] => return Ok(()),
            [Value::String(value)] => {
                crate::bignumeric::parse_scaled(value, false).ok_or("invalid numeric value")?
            }
            _ => return Err("invalid numeric value"),
        };
        self.count = self
            .count
            .checked_add(1)
            .ok_or("aggregate count overflow")?;
        self.squares += &value * &value;
        self.sum += value;
        Ok(())
    }

    fn combine(&mut self, other: &Self) -> Result<(), &'static str> {
        self.count = self
            .count
            .checked_add(other.count)
            .ok_or("aggregate count overflow")?;
        self.sum += &other.sum;
        self.squares += &other.squares;
        Ok(())
    }

    fn finalize(&mut self) -> Result<Option<Output>, &'static str> {
        if self.count < if SAMPLE { 2 } else { 1 } {
            return Ok(None);
        }
        let n = BigInt::from(self.count);
        let numerator = &n * &self.squares - &self.sum * &self.sum;
        let denominator = &n * BigInt::from(self.count - u64::from(SAMPLE)) * fixed_scale_squared();
        let numerator: f64 = numerator
            .to_string()
            .parse()
            .map_err(|_| "numeric statistic overflow")?;
        let denominator: f64 = denominator
            .to_string()
            .parse()
            .map_err(|_| "numeric statistic overflow")?;
        let value = numerator / denominator;
        Ok(Some(Output::Float(if ROOT { value.sqrt() } else { value })))
    }
}

#[derive(Default)]
struct FloatVariance<const SAMPLE: bool>(Stddev<SAMPLE>);
impl<const SAMPLE: bool> Aggregate for FloatVariance<SAMPLE> {
    fn update(&mut self, args: &[Value<'_>]) -> Result<(), &'static str> {
        self.0.update(args)
    }
    fn combine(&mut self, other: &Self) -> Result<(), &'static str> {
        self.0.combine(&other.0)
    }
    fn finalize(&mut self) -> Result<Option<Output>, &'static str> {
        Ok(match self.0.finalize()? {
            Some(Output::Float(value)) => Some(Output::Float(value * value)),
            other => other,
        })
    }
}

#[derive(Default)]
struct NumericPair<const MODE: u8> {
    count: u64,
    sx: BigInt,
    sy: BigInt,
    sxx: BigInt,
    syy: BigInt,
    sxy: BigInt,
}
impl<const MODE: u8> Aggregate for NumericPair<MODE> {
    fn update(&mut self, args: &[Value<'_>]) -> Result<(), &'static str> {
        let (a, b) = match args {
            [Value::Null, _] | [_, Value::Null] => return Ok(()),
            [Value::String(a), Value::String(b)] => (a, b),
            _ => return Err("invalid numeric statistics input"),
        };
        let x = crate::bignumeric::parse_scaled(a, false).ok_or("invalid numeric value")?;
        let y = crate::bignumeric::parse_scaled(b, false).ok_or("invalid numeric value")?;
        self.count = self
            .count
            .checked_add(1)
            .ok_or("aggregate count overflow")?;
        if MODE == 2 {
            self.sxx += &x * &x;
            self.syy += &y * &y;
        }
        self.sxy += &x * &y;
        self.sx += x;
        self.sy += y;
        Ok(())
    }
    fn combine(&mut self, other: &Self) -> Result<(), &'static str> {
        self.count = self
            .count
            .checked_add(other.count)
            .ok_or("aggregate count overflow")?;
        self.sx += &other.sx;
        self.sy += &other.sy;
        if MODE == 2 {
            self.sxx += &other.sxx;
            self.syy += &other.syy;
        }
        self.sxy += &other.sxy;
        Ok(())
    }
    fn finalize(&mut self) -> Result<Option<Output>, &'static str> {
        if self.count < if MODE == 0 { 1 } else { 2 } {
            return Ok(None);
        }
        let n = BigInt::from(self.count);
        let cov = &n * &self.sxy - &self.sx * &self.sy;
        let number = |n: &BigInt| {
            n.to_string()
                .parse::<f64>()
                .map_err(|_| "numeric statistic overflow")
        };
        let result = if MODE == 2 {
            let vx = &n * &self.sxx - &self.sx * &self.sx;
            let vy = &n * &self.syy - &self.sy * &self.sy;
            if vx == BigInt::from(0) || vy == BigInt::from(0) {
                f64::NAN
            } else {
                let estimate = number(&cov)? / (number(&vx)?.sqrt() * number(&vy)?.sqrt());
                if vx == vy && cov == vx {
                    1.0
                } else {
                    estimate.clamp(-1.0, 1.0)
                }
            }
        } else {
            let denominator =
                &n * BigInt::from(self.count - u64::from(MODE == 1)) * fixed_scale_squared();
            number(&cov)? / number(&denominator)?
        };
        Ok(Some(Output::Float(result)))
    }
}

#[derive(Default)]
struct FloatPair<const MODE: u8> {
    count: u64,
    scale_x: f64,
    scale_y: f64,
    mean_x: f64,
    mean_y: f64,
    m2_x: f64,
    m2_y: f64,
    cross: f64,
    nonfinite: bool,
}
impl<const MODE: u8> Aggregate for FloatPair<MODE> {
    fn update(&mut self, args: &[Value<'_>]) -> Result<(), &'static str> {
        let (x, y) = match args {
            [Value::Null, _] | [_, Value::Null] => return Ok(()),
            [Value::Float(x), Value::Float(y)] => (*x, *y),
            _ => return Err("invalid floating statistics input"),
        };
        self.count = self
            .count
            .checked_add(1)
            .ok_or("aggregate count overflow")?;
        if !x.is_finite() || !y.is_finite() {
            self.nonfinite = true;
            return Ok(());
        }
        if self.nonfinite {
            return Ok(());
        }
        if x.abs() > self.scale_x {
            let ratio = self.scale_x / x.abs();
            self.mean_x *= ratio;
            self.m2_x *= ratio * ratio;
            self.cross *= ratio;
            self.scale_x = x.abs();
        }
        if y.abs() > self.scale_y {
            let ratio = self.scale_y / y.abs();
            self.mean_y *= ratio;
            self.m2_y *= ratio * ratio;
            self.cross *= ratio;
            self.scale_y = y.abs();
        }
        let nx = if self.scale_x == 0.0 {
            0.0
        } else {
            x / self.scale_x
        };
        let ny = if self.scale_y == 0.0 {
            0.0
        } else {
            y / self.scale_y
        };
        let dx = nx - self.mean_x;
        let dy = ny - self.mean_y;
        self.mean_x += dx / self.count as f64;
        self.mean_y += dy / self.count as f64;
        if MODE == 2 {
            self.m2_x += dx * (nx - self.mean_x);
            self.m2_y += dy * (ny - self.mean_y);
        }
        self.cross += dx * (ny - self.mean_y);
        Ok(())
    }
    fn combine(&mut self, other: &Self) -> Result<(), &'static str> {
        if other.count == 0 {
            return Ok(());
        }
        if self.count == 0 {
            *self = Self {
                count: other.count,
                scale_x: other.scale_x,
                scale_y: other.scale_y,
                mean_x: other.mean_x,
                mean_y: other.mean_y,
                m2_x: other.m2_x,
                m2_y: other.m2_y,
                cross: other.cross,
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
        let sx = self.scale_x.max(other.scale_x);
        let sy = self.scale_y.max(other.scale_y);
        let ratio = |a: f64, b: f64| if b == 0.0 { 0.0 } else { a / b };
        let ax = ratio(self.scale_x, sx);
        let bx = ratio(other.scale_x, sx);
        let ay = ratio(self.scale_y, sy);
        let by = ratio(other.scale_y, sy);
        let dx = other.mean_x * bx - self.mean_x * ax;
        let dy = other.mean_y * by - self.mean_y * ay;
        let fraction = other.count as f64 / total as f64;
        let weight = self.count as f64 * fraction;
        self.cross = self.cross * ax * ay + other.cross * bx * by + dx * dy * weight;
        if MODE == 2 {
            self.m2_x = self.m2_x * ax * ax + other.m2_x * bx * bx + dx * dx * weight;
            self.m2_y = self.m2_y * ay * ay + other.m2_y * by * by + dy * dy * weight;
        }
        self.mean_x = self.mean_x * ax + dx * fraction;
        self.mean_y = self.mean_y * ay + dy * fraction;
        self.scale_x = sx;
        self.scale_y = sy;
        self.count = total;
        Ok(())
    }
    fn finalize(&mut self) -> Result<Option<Output>, &'static str> {
        if self.count < if MODE == 0 { 1 } else { 2 } {
            return Ok(None);
        }
        if self.nonfinite {
            return Ok(Some(Output::Float(f64::NAN)));
        }
        let result = if MODE == 2 {
            if self.m2_x <= 0.0 || self.m2_y <= 0.0 {
                f64::NAN
            } else {
                let denominator = if self.m2_x == self.m2_y {
                    self.m2_x
                } else {
                    self.m2_x.sqrt() * self.m2_y.sqrt()
                };
                (self.cross / denominator).clamp(-1.0, 1.0)
            }
        } else {
            let divisor = (self.count - u64::from(MODE == 1)) as f64;
            let low = self.scale_x.min(self.scale_y);
            let high = self.scale_x.max(self.scale_y);
            let coefficient = self.cross / divisor;
            let scaled = coefficient * high;
            if scaled.is_infinite() && coefficient.is_finite() {
                (coefficient * low) * high
            } else {
                scaled * low
            }
        };
        Ok(Some(Output::Float(result)))
    }
}

pub(crate) unsafe fn install(connection: duckdb::ffi::duckdb_connection) -> crate::Result<()> {
    let mut cov_pop = Registration::new("bq_window_covar_pop")?;
    cov_pop.add::<NumericPair<0>>(&[Type::String, Type::String], Type::Float)?;
    cov_pop.add::<FloatPair<0>>(&[Type::Float, Type::Float], Type::Float)?;
    unsafe {
        cov_pop.install(connection)?;
    }
    let mut cov_samp = Registration::new("bq_window_covar_samp")?;
    cov_samp.add::<NumericPair<1>>(&[Type::String, Type::String], Type::Float)?;
    cov_samp.add::<FloatPair<1>>(&[Type::Float, Type::Float], Type::Float)?;
    unsafe {
        cov_samp.install(connection)?;
    }
    let mut corr = Registration::new("bq_window_corr")?;
    corr.add::<NumericPair<2>>(&[Type::String, Type::String], Type::Float)?;
    corr.add::<FloatPair<2>>(&[Type::Float, Type::Float], Type::Float)?;
    unsafe {
        corr.install(connection)?;
    }
    let mut var_pop = Registration::new("bq_window_var_pop")?;
    var_pop.add::<NumericStat<false, false>>(&[Type::String], Type::Float)?;
    var_pop.add::<FloatVariance<false>>(&[Type::Float], Type::Float)?;
    unsafe {
        var_pop.install(connection)?;
    }
    let mut var_samp = Registration::new("bq_window_var_samp")?;
    var_samp.add::<NumericStat<true, false>>(&[Type::String], Type::Float)?;
    var_samp.add::<FloatVariance<true>>(&[Type::Float], Type::Float)?;
    unsafe {
        var_samp.install(connection)?;
    }
    let mut std_pop = Registration::new("bq_window_stddev_pop")?;
    std_pop.add::<NumericStat<false, true>>(&[Type::String], Type::Float)?;
    std_pop.add::<Stddev<false>>(&[Type::Float], Type::Float)?;
    unsafe {
        std_pop.install(connection)?;
    }
    let mut std_samp = Registration::new("bq_window_stddev_samp")?;
    std_samp.add::<NumericStat<true, true>>(&[Type::String], Type::Float)?;
    std_samp.add::<Stddev<true>>(&[Type::Float], Type::Float)?;
    unsafe {
        std_samp.install(connection)?;
    }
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
    fn pairwise_combine_preserves_correlation_and_null_pairs() {
        let mut left = FloatPair::<2>::default();
        let mut right = FloatPair::<2>::default();
        left.update(&[Value::Float(-1.0), Value::Float(1.0)])
            .unwrap();
        left.update(&[Value::Null, Value::Float(50.0)]).unwrap();
        right
            .update(&[Value::Float(1.0), Value::Float(-1.0)])
            .unwrap();
        left.combine(&right).unwrap();
        assert!(
            matches!(left.finalize().unwrap(), Some(Output::Float(value)) if (value + 1.0).abs() < 1e-14)
        );
        right
            .update(&[Value::Float(f64::INFINITY), Value::Float(1.0)])
            .unwrap();
        left.combine(&right).unwrap();
        assert!(matches!(left.finalize().unwrap(), Some(Output::Float(value)) if value.is_nan()));
    }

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
