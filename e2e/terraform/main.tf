terraform {
  required_providers {
    google = {
      source  = "hashicorp/google"
      version = "~> 6.0"
    }
  }
}

variable "endpoint" { type = string }
variable "suffix" { type = string }
variable "description" { type = string }

provider "google" {
  project                   = "e2e"
  region                    = "us-central1"
  access_token              = "local-emulator-token"
  big_query_custom_endpoint = var.endpoint
}

resource "google_bigquery_dataset" "test" {
  dataset_id                 = "terraform_${var.suffix}"
  location                   = "US"
  description                = var.description
  labels                     = { purpose = "testing" }
  delete_contents_on_destroy = true
}

resource "google_bigquery_table" "items" {
  dataset_id          = google_bigquery_dataset.test.dataset_id
  table_id            = "items"
  deletion_protection = false
  description         = var.description
  schema = jsonencode(concat([
    { name = "id", type = "INTEGER", mode = "NULLABLE" },
    { name = "name", type = "STRING", mode = "NULLABLE" },
  ], var.description == "updated" ? [{ name = "extra", type = "STRING", mode = "NULLABLE" }] : []))
}

resource "google_bigquery_table" "view" {
  dataset_id          = google_bigquery_dataset.test.dataset_id
  table_id            = "item_view"
  deletion_protection = false
  view {
    query          = "SELECT id, name FROM `e2e.${google_bigquery_dataset.test.dataset_id}.${google_bigquery_table.items.table_id}`${var.description == "updated" ? " WHERE id > 0" : ""}"
    use_legacy_sql = false
  }
}

resource "google_bigquery_dataset_access" "reader" {
  dataset_id    = google_bigquery_dataset.test.dataset_id
  role          = "READER"
  user_by_email = "reader@example.com"
}

resource "google_bigquery_routine" "double" {
  dataset_id      = google_bigquery_dataset.test.dataset_id
  routine_id      = "double_value"
  routine_type    = "SCALAR_FUNCTION"
  language        = "SQL"
  definition_body = var.description == "updated" ? "x * 3" : "x * 2"
  arguments {
    name      = "x"
    data_type = jsonencode({ typeKind = "INT64" })
  }
  return_type = jsonencode({ typeKind = "INT64" })
}

resource "google_bigquery_table_iam_member" "reader" {
  project    = "e2e"
  dataset_id = google_bigquery_dataset.test.dataset_id
  table_id   = google_bigquery_table.items.table_id
  role       = "roles/bigquery.dataViewer"
  member     = "user:reader@example.com"
}
