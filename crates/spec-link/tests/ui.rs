//! Compile-pass and compile-fail tests for `#[verifies]`, run against the
//! `spec-model` fixture specs instead of this repository's real specs.

use std::path::Path;

#[test]
fn ui() {
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../spec-model/tests/fixtures/openspec");
    // Inherited by the cargo/rustc processes trybuild spawns; this is the only
    // test in this binary, so no other thread reads the environment.
    std::env::set_var("SPEC_LINK_OPENSPEC_DIR", fixture);

    let cases = trybuild::TestCases::new();
    cases.pass("tests/ui/pass/*.rs");
    cases.compile_fail("tests/ui/fail/*.rs");
}
