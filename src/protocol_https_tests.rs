use super::{Api, Source};
use crate::{Args, Server, config};
use clap::Parser;
use native_tls::{Identity, TlsAcceptor};
use reqwest::Certificate;
use rmcp::ServiceExt;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::thread;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt};

fn openssl(directory: &Path, args: &[&str]) {
    let output = Command::new("openssl")
        .current_dir(directory)
        .args(args)
        .output()
        .expect("HTTPS integration requires the openssl executable");
    assert!(
        output.status.success(),
        "openssl {:?}: {}",
        args,
        String::from_utf8_lossy(&output.stderr)
    );
}

fn tls_material(directory: &Path) -> (TlsAcceptor, Certificate) {
    std::fs::write(
        directory.join("tls.cnf"),
        "[req]\ndistinguished_name=dn\n[dn]\n[ca_ext]\nbasicConstraints=critical,CA:TRUE\nkeyUsage=critical,keyCertSign\n[server_ext]\nbasicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature,keyEncipherment\nextendedKeyUsage=serverAuth\nsubjectAltName=IP:127.0.0.1\n",
    )
    .unwrap();
    openssl(
        directory,
        &[
            "req",
            "-x509",
            "-newkey",
            "rsa:2048",
            "-nodes",
            "-days",
            "1",
            "-config",
            "tls.cnf",
            "-extensions",
            "ca_ext",
            "-subj",
            "/CN=api2mcp test CA",
            "-keyout",
            "ca.key",
            "-out",
            "ca.pem",
        ],
    );
    openssl(
        directory,
        &[
            "req",
            "-newkey",
            "rsa:2048",
            "-nodes",
            "-config",
            "tls.cnf",
            "-subj",
            "/CN=api2mcp loopback",
            "-keyout",
            "server.key",
            "-out",
            "server.csr",
        ],
    );
    openssl(
        directory,
        &[
            "x509",
            "-req",
            "-in",
            "server.csr",
            "-CA",
            "ca.pem",
            "-CAkey",
            "ca.key",
            "-set_serial",
            "2",
            "-days",
            "1",
            "-extfile",
            "tls.cnf",
            "-extensions",
            "server_ext",
            "-out",
            "server.pem",
        ],
    );
    openssl(
        directory,
        &[
            "pkcs8",
            "-topk8",
            "-nocrypt",
            "-in",
            "server.key",
            "-out",
            "server.pkcs8",
        ],
    );

    let read = |file| std::fs::read(directory.join(file)).unwrap();
    let identity = Identity::from_pkcs8(&read("server.pem"), &read("server.pkcs8")).unwrap();
    (
        TlsAcceptor::new(identity).unwrap(),
        Certificate::from_pem(&read("ca.pem")).unwrap(),
    )
}

fn serve_https(
    listener: TcpListener,
    tls: TlsAcceptor,
    token: &'static str,
    ids: &'static [u8],
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        for id in ids {
            let (socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            socket
                .set_write_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut socket = tls.accept(socket).unwrap();
            let mut lines = BufReader::new(&mut socket).lines();
            assert_eq!(
                lines.next().unwrap().unwrap(),
                format!("GET /pets/{id} HTTP/1.1")
            );
            let headers: Vec<_> = lines
                .map(Result::unwrap)
                .take_while(|line| !line.is_empty())
                .collect();
            let authorization: Vec<_> = headers
                .iter()
                .filter_map(|line| {
                    let (name, value) = line.split_once(':').unwrap();
                    name.eq_ignore_ascii_case("authorization")
                        .then(|| value.trim())
                })
                .collect();
            assert_eq!(authorization, [token]);
            write!(
                socket,
                "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 2\r\n\r\nok"
            )
            .unwrap();
            socket.flush().unwrap();
        }
        listener.set_nonblocking(true).unwrap();
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    })
}

async fn send_and_read(
    writer: &mut tokio::io::WriteHalf<tokio::io::DuplexStream>,
    reader: &mut tokio::io::BufReader<tokio::io::ReadHalf<tokio::io::DuplexStream>>,
    message: Value,
) -> Value {
    writer
        .write_all(format!("{message}\n").as_bytes())
        .await
        .unwrap();
    let mut line = String::new();
    tokio::time::timeout(Duration::from_secs(10), reader.read_line(&mut line))
        .await
        .expect("timed out waiting for MCP response")
        .unwrap();
    serde_json::from_str(&line).unwrap()
}

#[tokio::test]
async fn mcp_switching_environments_sends_only_the_selected_https_token() {
    let directory = tempfile::tempdir().unwrap();
    let (tls, ca) = tls_material(directory.path());
    let staging = TcpListener::bind("127.0.0.1:0").unwrap();
    let production = TcpListener::bind("127.0.0.1:0").unwrap();
    let path = directory.path().join("catalog.json");
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/pets.yaml");
    std::fs::write(
        &path,
        json!({
            "name": "pets",
            "spec": file,
            "environments": {
                "staging": {"url": format!("https://{}", staging.local_addr().unwrap()), "allow": ["getPet"],
                    "headers": {"Authorization": "Bearer {env:CARGO_PKG_NAME}"}},
                "production": {"url": format!("https://{}", production.local_addr().unwrap()), "allow": ["getPet"],
                    "headers": {"Authorization": "Bearer {env:CARGO_PKG_VERSION}"}}
            },
            "tools": {"getPet": {"method": "GET", "path": "/pets/{id}", "enabled": true}}
        }).to_string(),
    ).unwrap();
    let args = Args::parse_from(["api2mcp", "--config", path.to_str().unwrap()]);
    let api = Api::new(
        Arc::new(Server {
            tools: config::load(&args).unwrap(),
            client: reqwest::Client::builder()
                .add_root_certificate(ca)
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(5))
                .build()
                .unwrap(),
        }),
        false,
        Source::new(&args).unwrap(),
    );

    let stage = serve_https(
        staging,
        tls.clone(),
        concat!("Bearer ", env!("CARGO_PKG_NAME")),
        &[1, 3],
    );
    let prod = serve_https(
        production,
        tls,
        concat!("Bearer ", env!("CARGO_PKG_VERSION")),
        &[2],
    );
    let (client, server) = tokio::io::duplex(8192);
    let server = tokio::spawn(async move {
        api.serve(tokio::io::split(server))
            .await
            .unwrap()
            .waiting()
            .await
            .unwrap();
    });
    let (reader, mut writer) = tokio::io::split(client);
    let mut reader = tokio::io::BufReader::new(reader);
    let init = send_and_read(&mut writer, &mut reader, json!({
        "jsonrpc": "2.0", "id": 0, "method": "initialize",
        "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "https-test", "version": "1"}}
    })).await;
    assert_eq!(init["id"], 0);
    assert!(init["result"].is_object(), "{init}");
    writer
        .write_all(b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n")
        .await
        .unwrap();

    for (id, name) in [
        (1, "staging.getPet"),
        (2, "production.getPet"),
        (3, "staging.getPet"),
    ] {
        let response = send_and_read(
            &mut writer,
            &mut reader,
            json!({
                "jsonrpc": "2.0", "id": id, "method": "tools/call",
                "params": {"name": name, "arguments": {"id": id.to_string()}}
            }),
        )
        .await;
        assert_eq!(response["id"], id);
        assert_eq!(
            response["result"]["content"],
            json!([{"type": "text", "text": "ok"}]),
            "{response}"
        );
    }

    stage.join().unwrap();
    prod.join().unwrap();
    writer.shutdown().await.unwrap();
    server.await.unwrap();
}
