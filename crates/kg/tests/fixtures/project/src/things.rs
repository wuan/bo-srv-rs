pub struct Thing;

impl Thing {
    pub const LIMIT: u32 = 1;

    pub fn method(&self) {}
}

pub trait Shape {
    fn area(&self) -> f64;
}

pub const MAX: u32 = 2;

pub fn build() {}

pub mod inner {
    pub fn nested() {}
}

#[cfg(test)]
mod tests {
    use spec_link::verifies;

    #[verifies("demo/two-things-become-one")]
    #[test]
    fn merges() {}
}
