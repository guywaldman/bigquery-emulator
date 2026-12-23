use serde_json::json;

#[test]
fn external_catalog_namespace_is_explicit() {
    let e = bq_engine::Engine::open(None).unwrap();
    let dataset = |name: &str| json!({"datasetReference":{"datasetId":name}});
    assert!(
        e.create_dataset("p", dataset("catalog-one.namespace"))
            .is_err()
    );
    for name in ["catalog-one", "catalog..bad", ".namespace"] {
        let mut request = dataset(name);
        request["externalCatalogDatasetOptions"] =
            json!({"defaultStorageLocationUri":"gs://catalog-one"});
        assert!(e.create_dataset("p", request).is_err());
    }
    let mut ordinary = dataset("ordinary");
    ordinary["externalCatalogDatasetOptions"] =
        json!({"defaultStorageLocationUri":"gs://ordinary"});
    assert!(e.create_dataset("p", ordinary).is_ok());
    assert!(matches!(
        e.delete_dataset("p", "invalid..name", true),
        Err(bq_engine::Error::Invalid(_))
    ));
    let mut request = dataset("catalog-one.namespace");
    request["externalCatalogDatasetOptions"] =
        json!({"defaultStorageLocationUri":"gs://catalog-one"});
    let created = e.create_dataset("p", request).unwrap();
    assert_eq!(created["catalogSource"], "BIGLAKE");
    let updated = e
        .update_dataset(
            "p",
            "catalog-one.namespace",
            json!({"description":"one", "catalogSource":"other"}),
            false,
        )
        .unwrap();
    assert_eq!(updated["catalogSource"], "BIGLAKE");
    let replaced = e
        .update_dataset(
            "p",
            "catalog-one.namespace",
            json!({"description":"two"}),
            true,
        )
        .unwrap();
    assert_eq!(replaced["catalogSource"], "BIGLAKE");
    let table = e.create_table("p", "catalog-one.namespace", json!({"tableReference":{"tableId":"t"},"schema":{"fields":[{"name":"v","type":"INTEGER"}]}})).unwrap();
    assert_eq!(
        table["tableReference"]["datasetId"],
        "catalog-one.namespace"
    );
    assert_eq!(
        e.get_table("p", "catalog-one.namespace", "t").unwrap()["schema"]["fields"][0]["name"],
        "v"
    );
    e.delete_dataset("p", "catalog-one.namespace", true)
        .unwrap();
}
