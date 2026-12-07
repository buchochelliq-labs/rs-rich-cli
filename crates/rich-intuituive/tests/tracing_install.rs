//! `install_tracing` sets the process's global subscriber once; a second
//! install returns intuiTUIve's own error, with tracing's as its source.
//! Its own binary, since a global subscriber outlives the test.

use std::error::Error;

use intuituive::App;
use intuituive::log::{InstallError, Log, install_tracing};

#[test]
fn a_second_install_is_an_install_error_with_a_source() {
    let mut made = None;
    let app = App::new(|| {
        let log = Log::new(10);
        made = Some(log);
        log.view()
    });
    let proxy = app.proxy();
    let mut driver = app.driver(20, 2);
    driver.settle();
    let log = made.expect("the app built its log");
    install_tracing(log, proxy.clone()).expect("the first install sets the default");
    let error: InstallError = install_tracing(log, proxy).unwrap_err();
    assert!(error.source().is_some(), "{error:?}");
    assert!(error.to_string().contains("set already"), "{error}");
}
