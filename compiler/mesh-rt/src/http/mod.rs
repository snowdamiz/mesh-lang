//! HTTP module for the Mesh standard library.
//!
//! Provides:
//! - **Router**: URL pattern matching with exact and wildcard routes
//! - **Server**: Blocking HTTP/HTTPS server with hand-rolled HTTP/1.1 parser, actor-per-connection
//! - **Client**: HTTP GET/POST requests using ureq
//! - **Request/Response**: Typed structs for request data and response construction
//!
//! ## Architecture
//!
//! The server uses the Mesh actor system (corosensei coroutines on M:N
//! scheduler) for per-connection handling. Each incoming request is dispatched
//! to a lightweight actor with a 64 KiB stack, wrapped in `catch_unwind` for
//! crash isolation. Blocking I/O is accepted within the actor context (similar
//! to BEAM NIFs) since each actor runs on a scheduler worker thread.
//!
//! Both plaintext HTTP (`mesh_http_serve`) and HTTPS (`mesh_http_serve_tls`)
//! share the same actor infrastructure via the `HttpStream` enum, which
//! dispatches between `TcpStream` and `StreamOwned<ServerConnection, TcpStream>`.

pub mod client;
pub mod router;
pub mod server;

pub use client::{
    mesh_http_body, mesh_http_body_bytes, mesh_http_build, mesh_http_cancel, mesh_http_client,
    mesh_http_client_close, mesh_http_header, mesh_http_json, mesh_http_max_redirects,
    mesh_http_max_response_bytes, mesh_http_metrics, mesh_http_query, mesh_http_retry_class,
    mesh_http_send, mesh_http_send_bearer, mesh_http_send_with, mesh_http_stage_timeout,
    mesh_http_stream, mesh_http_stream_bytes, mesh_http_timeout,
};
pub use router::{
    mesh_http_route, mesh_http_route_delete, mesh_http_route_get, mesh_http_route_post,
    mesh_http_route_put, mesh_http_router, mesh_http_use_middleware,
};
pub use server::{
    mesh_http_idempotency_key, mesh_http_request_body, mesh_http_request_body_bytes,
    mesh_http_request_header, mesh_http_request_id, mesh_http_request_method,
    mesh_http_request_param, mesh_http_request_path, mesh_http_request_query,
    mesh_http_response_bytes_new, mesh_http_response_bytes_with_headers, mesh_http_response_new,
    mesh_http_serve, mesh_http_serve_on, mesh_http_serve_tls, mesh_http_serve_tls_on,
};
