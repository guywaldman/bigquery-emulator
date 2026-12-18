use crate::{Error, Result};
use duckdb::{Connection, ffi};
use std::{ffi::CString, ops::Deref, path::Path, ptr, sync::Arc};
struct Database(ffi::duckdb_database);
unsafe impl Send for Database {}
unsafe impl Sync for Database {}
impl Drop for Database {
    fn drop(&mut self) {
        unsafe { ffi::duckdb_close(&mut self.0) }
    }
}
pub(crate) struct EngineConnection {
    connection: Connection,
    database: Arc<Database>,
}
impl EngineConnection {
    pub(crate) fn open(path: Option<&Path>) -> Result<Self> {
        #[cfg(unix)]
        let path = path
            .map(|p| {
                use std::os::unix::ffi::OsStrExt;
                CString::new(p.as_os_str().as_bytes())
            })
            .transpose()
            .map_err(|_| Error::Initialization("invalid database path"))?;
        #[cfg(not(unix))]
        let path = path
            .map(|p| p.to_str().ok_or(()))
            .transpose()
            .map_err(|_| Error::Initialization("invalid database path"))?
            .map(CString::new)
            .transpose()
            .map_err(|_| Error::Initialization("invalid database path"))?;
        let mut raw = ptr::null_mut();
        let status = unsafe {
            ffi::duckdb_open(path.as_ref().map_or(ptr::null(), |p| p.as_ptr()), &mut raw)
        };
        if status != ffi::DuckDBSuccess {
            if !raw.is_null() {
                unsafe { ffi::duckdb_close(&mut raw) };
            }
            return Err(Error::Initialization("unable to open database"));
        }
        let database = Arc::new(Database(raw));
        let connection = unsafe { Connection::open_from_raw(raw) }
            .map_err(|_| Error::Initialization("unable to open database"))?;
        Ok(Self {
            connection,
            database,
        })
    }
    pub(crate) fn register_aggregates(
        &self,
        install: impl FnOnce(ffi::duckdb_connection) -> Result<()>,
    ) -> Result<()> {
        struct Registration(ffi::duckdb_connection);
        impl Drop for Registration {
            fn drop(&mut self) {
                unsafe { ffi::duckdb_disconnect(&mut self.0) }
            }
        }
        let mut raw = ptr::null_mut();
        if unsafe { ffi::duckdb_connect(self.database.0, &mut raw) } != ffi::DuckDBSuccess {
            return Err(Error::Initialization("aggregate connection failed"));
        }
        let registration = Registration(raw);
        install(registration.0)
    }
    pub(crate) fn try_clone(&self) -> duckdb::Result<Self> {
        Ok(Self {
            connection: self.connection.try_clone()?,
            database: self.database.clone(),
        })
    }
}
impl Deref for EngineConnection {
    type Target = Connection;
    fn deref(&self) -> &Connection {
        &self.connection
    }
}
