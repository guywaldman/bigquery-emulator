use std::{env, fs, path::PathBuf};

fn main() {
    let root = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap()).join("../..");
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    if env::var_os("CARGO_FEATURE_REST").is_some() {
        let path = root.join("vendor/discovery/bigquery-v2.json");
        println!("cargo:rerun-if-changed={}", path.display());
        let document: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        let mut routes = Vec::new();
        collect(&document, &mut routes);
        let mut generated = String::from("pub static ROUTES: &[Route] = &[\n");
        for (id, method, path) in routes {
            generated.push_str(&format!(
                "Route {{ id: {id:?}, method: {method:?}, path: {path:?} }},\n"
            ));
        }
        generated.push_str("];\n");
        fs::write(out.join("routes.rs"), generated).unwrap();
    }
    #[cfg(feature = "grpc")]
    {
        let proto = root.join("vendor/googleapis");
        println!("cargo:rerun-if-changed={}", proto.display());
        unsafe {
            env::set_var("PROTOC", protoc_bin_vendored::protoc_bin_path().unwrap());
        }
        tonic_build::configure()
            .compile_protos(
                &[
                    proto.join("google/cloud/bigquery/storage/v1/storage.proto"),
                    proto.join("google/cloud/bigquery/storage/v1beta2/storage.proto"),
                ],
                &[proto],
            )
            .unwrap();
    }
}

fn collect(node: &serde_json::Value, routes: &mut Vec<(String, String, String)>) {
    if let Some(methods) = node.get("methods").and_then(|v| v.as_object()) {
        for method in methods.values() {
            routes.push((
                method["id"].as_str().unwrap().into(),
                method["httpMethod"].as_str().unwrap().into(),
                method["path"].as_str().unwrap().into(),
            ));
        }
    }
    if let Some(resources) = node.get("resources").and_then(|v| v.as_object()) {
        for resource in resources.values() {
            collect(resource, routes);
        }
    }
}
