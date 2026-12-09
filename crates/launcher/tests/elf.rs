#![cfg(target_os = "linux")]

use std::{env, fs};
use tinfoil_runtime::{Launch, attach};

#[test]
fn only_the_stock_linux_launcher_can_receive_a_bundle() {
    let launch = Launch::MixEval("Demo.CLI".into());
    let mut unrelated = fs::read(env::current_exe().unwrap()).unwrap();
    assert!(attach(&mut unrelated, "demo", &launch, b"payload").is_err());

    let launcher = fs::read(env!("CARGO_BIN_EXE_tinfoil-launcher")).unwrap();
    let mut host = launcher.clone();
    host[18..20].copy_from_slice(&183u16.to_le_bytes()); // EM_AARCH64
    assert!(attach(&mut host, "demo", &launch, b"payload").is_err());

    let mut host = launcher.clone();
    attach(&mut host, "demo", &launch, b"payload").unwrap();
    assert!(host.starts_with(&launcher));
    assert!(host.ends_with(b"TFOIL001"));
    assert!(attach(&mut host, "demo", &launch, b"payload").is_err());
}
