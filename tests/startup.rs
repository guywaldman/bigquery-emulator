#![cfg(all(feature = "bundled", feature = "rest"))]

use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpStream,
    process::{Command, Stdio},
    sync::mpsc,
    time::Duration,
};

#[test]
fn default_server_starts() {
    let mut command = Command::new(env!("CARGO_BIN_EXE_bigquery-emulator"));
    command.args(["--port", "0", "--log-level", "info"]);
    if cfg!(feature = "grpc") {
        command.args(["--grpc-port", "0"]);
    }
    let mut child = command
        .env_remove("BQ_EMULATOR_TOKEN")
        .env_remove("STORAGE_EMULATOR_HOST")
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stderr = child.stderr.take().unwrap();
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines() {
            if send.send(line).is_err() {
                break;
            }
        }
    });
    let result = (|| -> Result<(), Box<dyn std::error::Error>> {
        let mut rest = None;
        let mut grpc = false;
        for _ in 0..if cfg!(feature = "grpc") { 2 } else { 1 } {
            let line = receive.recv_timeout(Duration::from_secs(15))??;
            if let Some(address) = line.strip_prefix("REST http://") {
                rest = Some(address.to_owned());
            } else if line.starts_with("Storage gRPC ") {
                grpc = true;
            }
        }
        let mut stream = TcpStream::connect(rest.ok_or("REST listener missing")?)?;
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        stream.set_write_timeout(Some(Duration::from_secs(5)))?;
        let body = r#"{"query":"SELECT 1 AS x","useLegacySql":false}"#;
        write!(
            stream,
            "POST /bigquery/v2/projects/p/queries HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )?;
        let mut response = String::new();
        stream.read_to_string(&mut response)?;
        if (cfg!(feature = "grpc") && !grpc)
            || !response.starts_with("HTTP/1.1 200")
            || !response.contains("\"v\":\"1\"")
        {
            return Err("startup query failed".into());
        }
        Ok(())
    })();
    let _ = child.kill();
    child.wait().unwrap();
    result.unwrap();
}
