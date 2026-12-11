//! A tiny local HTTP server for tests: the first route whose key is contained in the request URL answers; anything else is a 404.
#![allow(dead_code)]
use serde_json::Value;
use std::sync::{Arc, Mutex};
#[derive(Debug, Clone)] pub struct Seen { pub url: String, pub headers: Vec<(String, String)> }
impl Seen { pub fn header(&self, k: &str) -> Option<&str> { self.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(k)).map(|(_, v)| v.as_str()) } }
pub struct Mock { pub base: String, pub seen: Arc<Mutex<Vec<Seen>>> }
impl Mock { pub fn requests(&self) -> Vec<Seen> { self.seen.lock().unwrap().clone() } }
pub fn mock(routes: Vec<(&str, Value)>) -> Mock { mock_bytes(routes.into_iter().map(|(k, v)| (k, v.to_string().into_bytes())).collect()) }
pub fn mock_bytes(routes: Vec<(&str, Vec<u8>)>) -> Mock {
    let routes: Vec<(String, Vec<u8>)> = routes.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let base = format!("http://{}", server.server_addr().to_ip().unwrap());
    let seen = Arc::new(Mutex::new(vec![])); let log = seen.clone();
    std::thread::spawn(move || {
        for req in server.incoming_requests() {
            let url = req.url().to_string();
            log.lock().unwrap().push(Seen { url: url.clone(), headers: req.headers().iter().map(|h| (h.field.to_string(), h.value.to_string())).collect() });
            let (code, payload) = match routes.iter().find(|(k, _)| url.contains(k.as_str())) { Some((_, v)) => (200, v.clone()), None => (404, b"{}".to_vec()) };
            let _ = req.respond(tiny_http::Response::from_data(payload).with_status_code(code));
        }
    });
    Mock { base, seen }
}

/// A stateful local server: `handler(method, url, headers, body) -> (status, body)`. Returns its base URL.
pub fn serve(handler: impl Fn(&str, &str, &[(String, String)], &str) -> (u16, String) + Send + 'static) -> String {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let base = format!("http://{}", server.server_addr().to_ip().unwrap());
    std::thread::spawn(move || {
        for mut req in server.incoming_requests() {
            let mut body = String::new();
            let _ = std::io::Read::read_to_string(req.as_reader(), &mut body);
            let headers: Vec<(String, String)> = req.headers().iter().map(|h| (h.field.to_string().to_lowercase(), h.value.to_string())).collect();
            let (code, payload) = handler(req.method().as_str(), req.url(), &headers, &body);
            let _ = req.respond(tiny_http::Response::from_string(payload).with_status_code(code));
        }
    });
    base
}
