#![cfg_attr(not(feature = "grpc"), no_std)]

pub fn accepts_bearer(expected: &str, authorization: Option<&str>) -> bool {
    use subtle::ConstantTimeEq;
    authorization
        .and_then(|value| value.split_once(' '))
        .is_some_and(|(scheme, token)| {
            scheme.eq_ignore_ascii_case("Bearer")
                && bool::from(expected.as_bytes().ct_eq(token.as_bytes()))
        })
}

#[cfg(feature = "rest")]
pub mod rest {
    pub const DISCOVERY: &str = include_str!("../../../vendor/discovery/bigquery-v2.json");

    pub struct Route {
        pub id: &'static str,
        pub method: &'static str,
        pub path: &'static str,
    }
    include!(concat!(env!("OUT_DIR"), "/routes.rs"));
}

#[cfg(feature = "grpc")]
#[allow(clippy::all)]
pub mod google {
    pub mod rpc {
        tonic::include_proto!("google.rpc");
    }
    pub mod cloud {
        pub mod bigquery {
            pub mod storage {
                pub mod v1beta2 {
                    tonic::include_proto!("google.cloud.bigquery.storage.v1beta2");
                }
                pub mod v1 {
                    tonic::include_proto!("google.cloud.bigquery.storage.v1");
                }
            }
        }
    }
}
