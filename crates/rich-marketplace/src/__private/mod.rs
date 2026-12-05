//! Not public API: what rs-rich-cli's other HTTPS clients share with
//! [`HttpsTransport`](crate::HttpsTransport) (`rich <url>`, the
//! marketplace's download statistics). These modules name `ureq` types, so
//! they are outside SemVer and may change in any release; rs-rich-cli
//! requires this crate at its exact version (`=X.Y.Z`) for them. Behind the
//! `http` feature.

pub mod redirect;
pub mod tls;
