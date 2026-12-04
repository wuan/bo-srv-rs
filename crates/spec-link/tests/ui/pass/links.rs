use spec_link::verifies;

#[verifies("demo/two-things-become-one")]
fn scenario() {}

/// Existing documentation is kept; the scenario text is appended.
#[verifies("demo/things-merge", "demo/a-widget-is-created")]
fn requirement_and_active_change_scenario() {}

#[verifies("demo/two-things-become-one")]
fn with_body() -> u32 {
    let value = 40;
    value + 2
}

#[test]
#[verifies("demo/legacy-still-works")]
fn below_the_test_attribute() {}

#[verifies("demo/legacy-still-works")]
#[test]
fn above_the_test_attribute() {}

fn main() {
    scenario();
    requirement_and_active_change_scenario();
    assert_eq!(with_body(), 42);
}
