use spec_link::verifies;

// Archived changes are not linkable, and every bad ID is reported.
#[verifies("demo/archived-scenario", "demo/two-things-become-one", "demo/nope")]
fn several() {}

fn main() {
    several();
}
