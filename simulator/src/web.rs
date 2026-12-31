use crate::band::Band;
use std::io::Read;
use tiny_http::{Header, Method, Request, Response};

pub fn serve(mut request: Request, origin: &str, band: &mut Band) {
    let (code, mime, body) = match (request.method(), request.url()) {
        (Method::Get, "/") => (200, "text/html", include_str!("../web/index.html").into()),
        (Method::Get, "/app.js") => (200, "text/javascript", include_str!("../web/app.js").into()),
        (Method::Get, "/button.js") => (
            200,
            "text/javascript",
            include_str!("../web/button.js").into(),
        ),
        (Method::Get, "/ring.js") => (
            200,
            "text/javascript",
            include_str!("../web/ring.js").into(),
        ),
        (Method::Get, "/style.css") => (200, "text/css", include_str!("../web/style.css").into()),
        (Method::Get, "/state") => (200, "application/json", band.state().to_string()),
        (Method::Get, "/catalog") => match Band::catalog() {
            Ok(v) => (200, "application/json", v.to_string()),
            Err(e) => (500, "text/plain", e),
        },
        (Method::Post, "/control") => {
            let mut origins = request.headers().iter().filter(|h| h.field.equiv("Origin"));
            if origins.next().map(|h| h.value.as_str()) != Some(origin) || origins.next().is_some()
            {
                (403, "text/plain", "Use the local simulator page".into())
            } else if !matches!(request.body_length(), Some(1..=1024)) {
                (413, "text/plain", "Invalid command size".into())
            } else {
                let mut body = Vec::new();
                let result = request
                    .as_reader()
                    .take(1024)
                    .read_to_end(&mut body)
                    .map_err(|e| e.to_string())
                    .and_then(|_| serde_json::from_slice(&body).map_err(|e| e.to_string()))
                    .and_then(|command| band.handle(command));
                match result {
                    Ok(()) => (204, "text/plain", String::new()),
                    Err(e) => (400, "text/plain", e),
                }
            }
        }
        _ => (404, "text/plain", "Unknown route".into()),
    };
    let mut response = Response::from_string(body).with_status_code(code);
    for (key, value) in [
        ("Content-Type", format!("{mime}; charset=utf-8")),
        ("Cache-Control", "no-store".into()),
        (
            "Content-Security-Policy",
            "default-src 'self'; frame-ancestors 'none'; style-src 'self' 'unsafe-inline'".into(),
        ),
    ] {
        response.add_header(Header::from_bytes(key, value).unwrap());
    }
    let _ = request.respond(response);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Write, net::TcpStream, time::Duration};

    #[test]
    fn only_valid_local_commands_change_the_band() {
        engine::storage::characters::install().unwrap();
        let mut band = Band::new(
            "clockwork_march".into(),
            "Robin".parse().unwrap(),
            true,
            crate::network::Network::isolated().unwrap(),
            true,
            None,
        )
        .unwrap();
        let server = tiny_http::Server::http(("127.0.0.1", 0)).unwrap();
        let address = server.server_addr().to_ip().unwrap();
        let origin = format!("http://{address}");
        let add = r#"{"action":"add","character":"Wren"}"#;
        for (source, body, status) in [
            ("https://example.org", add, 403),
            (origin.as_str(), "{}", 400),
            (origin.as_str(), "", 413),
            (origin.as_str(), add, 204),
        ] {
            let mut socket = TcpStream::connect(address).unwrap();
            let timeout = Duration::from_secs(3);
            socket.set_read_timeout(Some(timeout)).unwrap();
            write!(socket, "POST /control HTTP/1.1\r\nHost: {address}\r\nOrigin: {source}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
            let request = server.recv_timeout(timeout).unwrap().unwrap();
            serve(request, &origin, &mut band);
            let mut response = String::new();
            socket.read_to_string(&mut response).unwrap();
            assert!(
                response.starts_with(&format!("HTTP/1.1 {status} ")),
                "{response}"
            );
        }
        assert_eq!(band.state()["devices"].as_array().unwrap().len(), 2);
    }
}
