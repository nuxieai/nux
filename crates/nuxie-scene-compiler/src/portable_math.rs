//! Float functions that give the same bits on every build host.
//!
//! The publisher runs as wasm, where Rust's float functions come from the
//! pure-Rust `libm`. A native build calls the host's C math library instead,
//! and hosts round some results differently in the last bit (glibc versions
//! disagree with each other and with macOS). A file compiled natively, in a
//! test or a tool, then differs from the published one. Compiler geometry
//! calls these methods so every build computes what the wasm publisher does.

pub trait PortableMath: Copy {
    fn portable_sin(self) -> Self;
    fn portable_cos(self) -> Self;
    fn portable_sin_cos(self) -> (Self, Self);
    fn portable_tan(self) -> Self;
    /// `self.atan2(x)`: the angle of the point (x, self).
    fn portable_atan2(self, x: Self) -> Self;
    fn portable_hypot(self, other: Self) -> Self;
}

impl PortableMath for f64 {
    fn portable_sin(self) -> Self {
        libm::sin(self)
    }
    fn portable_cos(self) -> Self {
        libm::cos(self)
    }
    fn portable_sin_cos(self) -> (Self, Self) {
        (libm::sin(self), libm::cos(self))
    }
    fn portable_tan(self) -> Self {
        libm::tan(self)
    }
    fn portable_atan2(self, x: Self) -> Self {
        libm::atan2(self, x)
    }
    fn portable_hypot(self, other: Self) -> Self {
        libm::hypot(self, other)
    }
}

impl PortableMath for f32 {
    fn portable_sin(self) -> Self {
        libm::sinf(self)
    }
    fn portable_cos(self) -> Self {
        libm::cosf(self)
    }
    fn portable_sin_cos(self) -> (Self, Self) {
        (libm::sinf(self), libm::cosf(self))
    }
    fn portable_tan(self) -> Self {
        libm::tanf(self)
    }
    fn portable_atan2(self, x: Self) -> Self {
        libm::atan2f(self, x)
    }
    fn portable_hypot(self, other: Self) -> Self {
        libm::hypotf(self, other)
    }
}
