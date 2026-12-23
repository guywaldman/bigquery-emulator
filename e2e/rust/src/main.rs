use google_cloud_bigquery::{
    client::{Read, Write},
    model::{ArrowRecordBatch, ArrowSchema, DataFormat, ReadSession},
};
use google_cloud_bigquery_v2::{
    client::{DatasetService, JobService},
    model::{Dataset, DatasetReference, QueryRequest},
};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let endpoint =
        std::env::var("BIGQUERY_ENDPOINT").unwrap_or_else(|_| "http://127.0.0.1:9050".into());
    let storage_endpoint =
        std::env::var("BIGQUERY_STORAGE_ENDPOINT").unwrap_or_else(|_| "127.0.0.1:9060".into());
    let dataset = format!(
        "rust_sdk_{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
    );
    let credentials = google_cloud_auth::credentials::anonymous::Builder::new().build();
    let datasets = DatasetService::builder()
        .with_endpoint(&endpoint)
        .with_credentials(credentials.clone())
        .build()
        .await?;
    datasets
        .insert_dataset()
        .set_project_id("e2e")
        .set_dataset(
            Dataset::new().set_dataset_reference(
                DatasetReference::new()
                    .set_project_id("e2e")
                    .set_dataset_id(&dataset),
            ),
        )
        .send()
        .await?;
    let client = JobService::builder()
        .with_endpoint(&endpoint)
        .with_credentials(credentials.clone())
        .build()
        .await?;
    for sql in [
        format!("CREATE TABLE `e2e.{dataset}.test` (id BIGINT)"),
        format!("SELECT id FROM `e2e.{dataset}.test`"),
    ] {
        let response = client
            .query()
            .set_project_id("e2e")
            .set_query_request(QueryRequest::new().set_query(&sql))
            .send()
            .await?;
        if sql.starts_with("SELECT") {
            assert_eq!(response.rows.len(), 0);
        }
    }
    let batch = arrow_array::RecordBatch::try_from_iter(vec![(
        "id",
        std::sync::Arc::new(arrow_array::Int64Array::from(vec![42])) as arrow_array::ArrayRef,
    )])?;
    let options = arrow_ipc::writer::IpcWriteOptions::default();
    let generator = arrow_ipc::writer::IpcDataGenerator::default();
    let mut tracker = arrow_ipc::writer::DictionaryTracker::new(false);
    let mut schema = Vec::new();
    arrow_ipc::writer::write_message(
        &mut schema,
        generator.schema_to_bytes_with_dictionary_tracker(&batch.schema(), &mut tracker, &options),
        &options,
    )?;
    let mut data = Vec::new();
    let (_, encoded) = generator.encode(&batch, &mut tracker, &options, &mut Default::default())?;
    arrow_ipc::writer::write_message(&mut data, encoded, &options)?;
    let writer = Write::builder()
        .with_endpoint(format!("http://{storage_endpoint}"))
        .with_credentials(credentials.clone())
        .build()
        .await?;
    let writer = writer
        .open_default_stream(format!("projects/e2e/datasets/{dataset}/tables/test"))
        .build_arrow(ArrowSchema::new().set_serialized_schema(schema))
        .await?;
    writer
        .append(ArrowRecordBatch::new().set_serialized_record_batch(data))
        .send()
        .await?;
    let reader = Read::builder()
        .with_endpoint(format!("http://{storage_endpoint}"))
        .with_credentials(credentials)
        .build()
        .await?;
    let session = reader
        .create_read_session()
        .set_parent("projects/e2e")
        .set_read_session(
            ReadSession::new()
                .set_data_format(DataFormat::Arrow)
                .set_table(format!("projects/e2e/datasets/{dataset}/tables/test")),
        )
        .set_max_stream_count(1)
        .send()
        .await?;
    assert!(!session.streams.is_empty());
    let mut stream = reader
        .read_rows()
        .set_read_stream(&session.streams[0].name)
        .send()
        .await?;
    let response = stream
        .next()
        .await
        .transpose()?
        .expect("missing read response");
    assert_eq!(response.row_count, 1);
    println!("REST query, Storage append and read passed");
    Ok(())
}
