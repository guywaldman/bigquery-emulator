mod domain;

use duckdb::{
    Connection,
    arrow::{
        array::{
            Array, BinaryArray, BinaryBuilder, Int64Array, Int64Builder, RecordBatch, StringArray,
            StringBuilder,
        },
        datatypes::DataType,
    },
    vscalar::arrow::{ArrowFunctionSignature, VArrowScalar},
};
use std::{
    error::Error,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    sync::Arc,
};

macro_rules! unary {
    ($name:ident, $input:ty, $input_type:expr, $output:ty, $output_type:expr, $f:expr) => {
        struct $name<const SAFE: bool>;
        impl<const SAFE: bool> VArrowScalar for $name<SAFE> {
            type State = ();
            fn signatures() -> Vec<ArrowFunctionSignature> {
                vec![ArrowFunctionSignature::exact(
                    vec![$input_type],
                    $output_type,
                )]
            }
            fn invoke(_: &(), batch: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
                let input = batch.column(0).as_any().downcast_ref::<$input>().unwrap();
                let mut output = <$output>::new();
                for i in 0..batch.num_rows() {
                    if input.is_null(i) {
                        output.append_null();
                        continue;
                    }
                    match ($f)(input.value(i)) {
                        Ok(Some(value)) => output.append_value(value),
                        Ok(None) => output.append_null(),
                        Err(_) if SAFE => output.append_null(),
                        Err(error) => return Err(error.into()),
                    }
                }
                Ok(Arc::new(output.finish()))
            }
        }
    };
}

struct PackedIp([u8; 16], usize);
impl AsRef<[u8]> for PackedIp {
    fn as_ref(&self) -> &[u8] {
        &self.0[..self.1]
    }
}

unary!(
    IpFromString,
    StringArray,
    DataType::Utf8,
    BinaryBuilder,
    DataType::Binary,
    |s: &str| -> Result<Option<PackedIp>, &'static str> {
        let ip: IpAddr = s.parse().map_err(|_| "invalid IP address")?;
        Ok(Some(match ip {
            IpAddr::V4(ip) => {
                let mut b = [0; 16];
                b[..4].copy_from_slice(&ip.octets());
                PackedIp(b, 4)
            }
            IpAddr::V6(ip) => PackedIp(ip.octets(), 16),
        }))
    }
);
unary!(
    IpToString,
    BinaryArray,
    DataType::Binary,
    StringBuilder,
    DataType::Utf8,
    |b: &[u8]| -> Result<Option<String>, &'static str> {
        Ok(Some(match b.len() {
            4 => Ipv4Addr::from(<[u8; 4]>::try_from(b).unwrap()).to_string(),
            16 if b[..12] == [0; 12] && (b[12] != 0 || b[13] != 0) => {
                format!("::{}", Ipv4Addr::new(b[12], b[13], b[14], b[15]))
            }
            16 => Ipv6Addr::from(<[u8; 16]>::try_from(b).unwrap()).to_string(),
            _ => return Err("invalid IP address length"),
        }))
    }
);
unary!(
    Ipv4FromInt64,
    Int64Array,
    DataType::Int64,
    BinaryBuilder,
    DataType::Binary,
    |n: i64| -> Result<Option<[u8; 4]>, &'static str> {
        if !(-2147483648..=4294967295).contains(&n) {
            return Err("invalid IPv4 integer");
        }
        Ok(Some((n as u32).to_be_bytes()))
    }
);
unary!(
    Ipv4ToInt64,
    BinaryArray,
    DataType::Binary,
    Int64Builder,
    DataType::Int64,
    |b: &[u8]| -> Result<Option<i64>, &'static str> {
        let b: [u8; 4] = b.try_into().map_err(|_| "invalid IPv4 address length")?;
        Ok(Some(i64::from(u32::from_be_bytes(b))))
    }
);
macro_rules! domain_function {
    ($name:ident, $function:ident) => {
        struct $name;
        impl VArrowScalar for $name {
            type State = ();
            fn signatures() -> Vec<ArrowFunctionSignature> {
                vec![ArrowFunctionSignature::exact(
                    vec![DataType::Utf8],
                    DataType::Utf8,
                )]
            }
            fn invoke(_: &(), batch: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
                let input = batch
                    .column(0)
                    .as_any()
                    .downcast_ref::<StringArray>()
                    .unwrap();
                let mut output = StringBuilder::new();
                for i in 0..batch.num_rows() {
                    match (!input.is_null(i))
                        .then(|| domain::$function(input.value(i)))
                        .flatten()
                    {
                        Some(value) => output.append_value(value),
                        None => output.append_null(),
                    }
                }
                Ok(Arc::new(output.finish()))
            }
        }
    };
}
domain_function!(Host, host);
domain_function!(PublicSuffix, public_suffix);
domain_function!(RegDomain, reg_domain);

struct Mask<const TRUNC: bool, const SAFE: bool>;
impl<const TRUNC: bool, const SAFE: bool> VArrowScalar for Mask<TRUNC, SAFE> {
    type State = ();
    fn signatures() -> Vec<ArrowFunctionSignature> {
        vec![ArrowFunctionSignature::exact(
            vec![
                if TRUNC {
                    DataType::Binary
                } else {
                    DataType::Int64
                },
                DataType::Int64,
            ],
            DataType::Binary,
        )]
    }
    fn invoke(_: &(), batch: RecordBatch) -> Result<Arc<dyn Array>, Box<dyn Error>> {
        let input = batch.column(0);
        let lengths = input.as_any().downcast_ref::<Int64Array>();
        let addresses = input.as_any().downcast_ref::<BinaryArray>();
        let prefixes = batch
            .column(1)
            .as_any()
            .downcast_ref::<Int64Array>()
            .unwrap();
        let mut output = BinaryBuilder::new();
        for i in 0..batch.num_rows() {
            if input.is_null(i) || prefixes.is_null(i) {
                output.append_null();
                continue;
            }
            let addr = addresses.map(|v| v.value(i));
            let len = addr.map_or_else(|| lengths.unwrap().value(i), |v| v.len() as i64);
            let bits = prefixes.value(i);
            if !matches!(len, 4 | 16) || bits < 0 || bits > len * 8 {
                if SAFE {
                    output.append_null();
                    continue;
                }
                return Err("invalid IP mask or prefix length".into());
            }
            let mut result = [0u8; 16];
            for (j, byte) in result[..len as usize].iter_mut().enumerate() {
                let remaining = bits - j as i64 * 8;
                let mask = if remaining >= 8 {
                    255
                } else if remaining <= 0 {
                    0
                } else {
                    255u8 << (8 - remaining)
                };
                *byte = addr.map_or(mask, |v| v[j] & mask);
            }
            output.append_value(&result[..len as usize]);
        }
        Ok(Arc::new(output.finish()))
    }
}

pub(super) fn install(db: &Connection) -> duckdb::Result<()> {
    macro_rules! register {
        ($typ:ident, $name:literal) => {{
            db.register_scalar_function::<$typ<false>>(concat!("bq_net_", $name))?;
            db.register_scalar_function::<$typ<true>>(concat!("bq_net_safe_", $name))?;
        }};
    }
    register!(IpFromString, "ip_from_string");
    register!(IpToString, "ip_to_string");
    register!(Ipv4FromInt64, "ipv4_from_int64");
    register!(Ipv4ToInt64, "ipv4_to_int64");
    db.register_scalar_function::<Mask<false, false>>("bq_net_ip_net_mask")?;
    db.register_scalar_function::<Mask<false, true>>("bq_net_safe_ip_net_mask")?;
    db.register_scalar_function::<Mask<true, false>>("bq_net_ip_trunc")?;
    db.register_scalar_function::<Mask<true, true>>("bq_net_safe_ip_trunc")?;
    db.register_scalar_function::<Host>("bq_net_host")?;
    db.register_scalar_function::<PublicSuffix>("bq_net_public_suffix")?;
    db.register_scalar_function::<RegDomain>("bq_net_reg_domain")?;
    Ok(())
}
