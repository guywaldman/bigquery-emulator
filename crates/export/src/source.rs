use crate::Destinations;
use bq_engine::{Error, Result};
use std::{fs::File, io::Read, path::Path};

impl Destinations {
    pub fn open_source(&self, uri: &str) -> Result<Box<dyn Read + Send>> {
        let path = uri
            .strip_prefix("gs://")
            .ok_or_else(|| Error::Invalid("source must be a gs:// URI".into()))?;
        let (bucket, object) = path
            .split_once('/')
            .ok_or_else(|| Error::Invalid("invalid source URI".into()))?;
        if bucket.is_empty()
            || bucket == "."
            || bucket == ".."
            || path.contains('\\')
            || bucket.contains(':')
            || object
                .split('/')
                .any(|part| part.is_empty() || part == "." || part == "..")
        {
            return Err(Error::Invalid("invalid source URI".into()));
        }
        if let Some(endpoint) = &self.endpoint {
            #[cfg(feature = "gcs")]
            {
                let mut url =
                    reqwest::Url::parse(endpoint).map_err(|e| Error::Invalid(e.to_string()))?;
                url.path_segments_mut()
                    .map_err(|_| Error::Invalid("invalid GCS endpoint".into()))?
                    .extend(["storage", "v1", "b", bucket, "o", object]);
                let response = reqwest::blocking::Client::new()
                    .get(url)
                    .query(&[("alt", "media")])
                    .send()
                    .map_err(|e| Error::Internal(e.to_string()))?;
                if !response.status().is_success() {
                    return Err(Error::NotFound(format!(
                        "source object: {}",
                        response.status()
                    )));
                }
                return Ok(Box::new(response));
            }
            #[cfg(not(feature = "gcs"))]
            {
                let _ = endpoint;
                return Err(Error::Invalid("GCS support is disabled".into()));
            }
        }
        let root = self
            .root
            .canonicalize()
            .map_err(|e| Error::NotFound(e.to_string()))?;
        let source = root
            .join(Path::new(path))
            .canonicalize()
            .map_err(|e| Error::NotFound(e.to_string()))?;
        if !source.starts_with(root) {
            return Err(Error::Invalid("source escapes root".into()));
        }
        Ok(Box::new(
            File::open(source).map_err(|e| Error::NotFound(e.to_string()))?,
        ))
    }
}
