#![cfg_attr(not(feature = "grpc"), no_std)]

#[cfg(feature = "rest")]
pub mod rest {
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
                pub mod v1 {
                    tonic::include_proto!("google.cloud.bigquery.storage.v1");
                }
            }
        }
    }
}
